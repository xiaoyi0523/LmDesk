//! 统一任务中心（路线图 TASK01-04）：任务记录持久化、重启核对、定时计划计算。
//! 执行本身仍在各模块（查询/传输/同步/AI…），这里统一 ID/状态/取消与重试口径。
use super::*;
use crate::audit::{ensure_safety_tables, redact_text};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus { Queued, Running, Paused, Completed, Partial, Failed, Cancelled, Unknown }
impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self { Self::Queued=>"queued",Self::Running=>"running",Self::Paused=>"paused",
            Self::Completed=>"completed",Self::Partial=>"partial",Self::Failed=>"failed",
            Self::Cancelled=>"cancelled",Self::Unknown=>"unknown" }
    }
    pub fn parse(s: &str) -> Self {
        match s { "running"=>Self::Running,"paused"=>Self::Paused,"completed"=>Self::Completed,
            "partial"=>Self::Partial,"failed"=>Self::Failed,"cancelled"=>Self::Cancelled,
            "unknown"=>Self::Unknown,_=>Self::Queued }
    }
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Completed|Self::Partial|Self::Failed|Self::Cancelled)
    }
    pub fn label(&self) -> &'static str {
        match self { Self::Queued=>"排队中",Self::Running=>"运行中",Self::Paused=>"已暂停",
            Self::Completed=>"已完成",Self::Partial=>"部分成功",Self::Failed=>"失败",
            Self::Cancelled=>"已取消",Self::Unknown=>"结果未知，需核对" }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRecord {
    #[serde(default)] pub id: String,
    /// query/backup/transfer/sync/script/docker_build/ai/…
    pub kind: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub source: String,
    #[serde(default)] pub project: String,
    #[serde(default)] pub asset_id: String,
    #[serde(default)] pub target: String,
    #[serde(default = "default_status")] pub status: TaskStatus,
    /// 0..=1，未知进度用 -1（界面显示不确定进度，不假装百分比）。
    #[serde(default = "unknown_progress")] pub progress: f64,
    #[serde(default)] pub started_at: i64,
    #[serde(default)] pub finished_at: i64,
    #[serde(default)] pub error: String,
    #[serde(default)] pub detail: String,
    #[serde(default)] pub supports_pause: bool,
    #[serde(default = "yes")] pub supports_cancel: bool,
    #[serde(default)] pub supports_retry: bool,
    /// 写入类任务：结果未知时禁止直接重试（TASK03）。
    #[serde(default)] pub is_write: bool,
    /// 传输已确认偏移：重启后可续传的依据。
    #[serde(default)] pub resume_offset: Option<i64>,
    /// 真执行 payload（动作/目标/脚本，29/30 重试按此重跑）。
    #[serde(default)] pub payload: serde_json::Value,
    #[serde(default)] pub log: String,
    #[serde(default = "one")] pub attempt: u32,
    #[serde(default)] pub parent_id: String,
    #[serde(default)] pub schedule_id: String,
}
fn one() -> u32 { 1 }
fn default_status() -> TaskStatus { TaskStatus::Queued }
fn unknown_progress() -> f64 { -1.0 }
fn yes() -> bool { true }
impl TaskRecord {
    pub fn new(kind: &str, title: &str) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), kind: kind.into(), title: title.into(),
            source: String::new(), project: String::new(), asset_id: String::new(),
            target: String::new(), status: TaskStatus::Queued, progress: -1.0,
            started_at: 0, finished_at: 0, error: String::new(), detail: String::new(),
            supports_pause: false, supports_cancel: true, supports_retry: false,
            is_write: false, resume_offset: None, payload: serde_json::Value::Null,
            log: String::new(), attempt: 1, parent_id: String::new(),
            schedule_id: String::new() }
    }
    pub fn duration_ms(&self, now: i64) -> i64 {
        if self.started_at == 0 { return 0; }
        let end = if self.finished_at > 0 { self.finished_at } else { now };
        (end - self.started_at).max(0) * 1000
    }
    /// 只展示真正支持的操作（TASK02）。
    pub fn available_actions(&self) -> Vec<&'static str> {
        let mut a = vec!["detail"];
        if self.supports_pause && self.status == TaskStatus::Running { a.push("pause"); }
        if self.supports_cancel && matches!(self.status, TaskStatus::Queued|TaskStatus::Running) {
            a.push("cancel");
        }
        if self.can_retry() { a.push("retry"); }
        a
    }
    pub fn can_retry(&self) -> bool {
        // TASK03：写入结果未知禁止直接重复执行，必须先核对。
        if self.status == TaskStatus::Unknown && self.is_write { return false; }
        self.supports_retry && matches!(self.status,
            TaskStatus::Failed|TaskStatus::Cancelled|TaskStatus::Partial|TaskStatus::Paused)
    }
    pub fn retry_block_reason(&self) -> Option<&'static str> {
        if self.status == TaskStatus::Unknown && self.is_write {
            Some("写入结果未知，请先核对目标数据，确认未生效后才能重试")
        } else if !self.supports_retry { Some("该任务不支持重试") } else { None }
    }
}

/// 任务状态机（30）：非法转换拒绝。
pub fn valid_transition(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    if from == to { return true; }
    matches!((from, to),
        (Queued, Running) | (Queued, Cancelled) | (Queued, Paused)
        | (Running, Paused) | (Running, Completed) | (Running, Partial)
        | (Running, Failed) | (Running, Cancelled) | (Running, Unknown)
        | (Paused, Running) | (Paused, Cancelled) | (Paused, Queued)
        | (Failed, Queued) | (Cancelled, Queued) | (Partial, Queued)
        | (Unknown, Queued) | (Unknown, Cancelled))
}
/// TASK03 重启核对：运行中/排队任务按类型落位，返回变更后的记录。
/// 写入 -> Unknown（需核对）；可续传传输（有已确认偏移）-> Paused（可恢复）；
/// 只读查询等 -> Cancelled（重启后不自动重跑）。
pub fn reconcile_task(mut task: TaskRecord, now: i64) -> TaskRecord {
    if !matches!(task.status, TaskStatus::Running | TaskStatus::Queued) { return task; }
    if task.kind == "transfer" && task.resume_offset.is_some() {
        task.status = TaskStatus::Paused;
        task.detail = format!("应用重启，已确认偏移 {} 字节，可继续传输",
            task.resume_offset.unwrap_or(0));
    } else if task.is_write {
        task.status = TaskStatus::Unknown;
        task.error = "应用重启时任务未完成，写入结果未知，请核对后再决定是否重试".into();
    } else {
        task.status = TaskStatus::Cancelled;
        task.error = "应用重启，任务未自动重跑".into();
    }
    task.finished_at = now;
    task
}

// ---------- TASK04 定时任务 ----------
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedPolicy { Skip, #[default] RunOnce, RunAll }
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConcurrencyPolicy { #[default] SkipIfRunning, Queue, AllowParallel }
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)] pub id: String,
    #[serde(default)] pub name: String,
    /// interval（每 N 分钟）| daily（每天 HH:MM）| weekly（每周 weekday HH:MM，0=周日）
    pub kind: String,
    #[serde(default)] pub interval_minutes: u32,
    #[serde(default)] pub hour: u32, #[serde(default)] pub minute: u32,
    #[serde(default)] pub weekday: u32,
    /// 时区偏移分钟（东八区 480）；按此时区墙钟计算。
    #[serde(default = "default_tz")] pub tz_offset_minutes: i32,
    #[serde(default = "default_missed")] pub missed: MissedPolicy,
    #[serde(default = "default_concurrency")] pub concurrency: ConcurrencyPolicy,
    #[serde(default = "yes")] pub notify_on_failure: bool,
    #[serde(default = "yes")] pub enabled: bool,
    #[serde(default)] pub payload: serde_json::Value,
    /// interval 锚点（创建/上次计划时刻），next 以锚点网格计算不漂移（31）。
    #[serde(default)] pub anchor_at: i64,
    #[serde(default)] pub last_run_at: i64,
    #[serde(default)] pub next_run_at: i64,
    /// IANA 时区名（空=系统时区）；tz_offset_minutes 为其当前偏移缓存。
    #[serde(default)] pub tz_name: String,
    #[serde(default)] pub timeout_secs: u64,
    #[serde(default)] pub failure_policy: String,
    /// kind=cron 的表达式（5/6 段）；也可只写 payload.spec.schedule.cron，
    /// 保存时由 validate/next_run 统一读取（字段优先）。
    #[serde(default)] pub cron_expr: String,
    /// kind=once 的执行时刻（Unix 秒）；也可写 spec.schedule.run_at。
    #[serde(default)] pub run_at: i64,
    /// 最近一次运行状态（schedule_list 附带填充，不落库语义）。
    #[serde(default)] pub last_status: String,
}
fn default_tz() -> i32 { 480 }
fn default_missed() -> MissedPolicy { MissedPolicy::RunOnce }
fn default_concurrency() -> ConcurrencyPolicy { ConcurrencyPolicy::SkipIfRunning }
/// 系统时区当前偏移分钟（31：不再写死 480）。
pub fn system_tz_offset_minutes() -> i32 {
    use chrono::Offset as _;
    chrono::Local::now().offset().fix().local_minus_utc() / 60
}
impl Schedule {
    /// pipeline spec（payload={action:'pipeline',spec:{...}}），旧 payload 为 None。
    pub fn spec(&self) -> Option<&serde_json::Value> {
        if self.payload.get("action").and_then(|v| v.as_str()) == Some("pipeline") {
            self.payload.get("spec")
        } else { None }
    }
    pub fn cron_expr(&self) -> String {
        if !self.cron_expr.trim().is_empty() { return self.cron_expr.trim().to_string(); }
        self.spec().and_then(|s| s.pointer("/schedule/cron"))
            .and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
    }
    pub fn run_at(&self) -> i64 {
        if self.run_at > 0 { return self.run_at; }
        self.spec().and_then(|s| s.pointer("/schedule/run_at"))
            .and_then(|v| v.as_i64()).unwrap_or(0)
    }
    /// spec.schedule.timezone 覆盖 tz_name。
    pub fn tz_name_eff(&self) -> String {
        if !self.tz_name.trim().is_empty() { return self.tz_name.trim().to_string(); }
        self.spec().and_then(|s| s.pointer("/schedule/timezone"))
            .and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
    }
    pub fn validate(&self) -> std::result::Result<(), String> {
        match self.kind.as_str() {
            "interval" if self.interval_minutes == 0 =>
                return Err("间隔分钟必须大于 0".into()),
            "daily" | "weekly" if self.hour > 23 || self.minute > 59 || self.weekday > 6 =>
                return Err("执行时间/星期无效".into()),
            "cron" => {
                let expr = self.cron_expr();
                if expr.is_empty() { return Err("cron 任务须填表达式".into()); }
                crate::schedule_logic::parse_cron(&expr)?;
            }
            "once" if self.run_at() <= 0 =>
                return Err("一次性任务须填执行时间 run_at".into()),
            "interval" | "daily" | "weekly" | "once" => {}
            other => return Err(format!("未知定时类型：{other}")),
        }
        let action = self.payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
        if action == "pipeline" {
            let spec = self.payload.get("spec")
                .ok_or("流水线任务缺少 spec")?;
            let errs = crate::schedule_logic::validate_spec(spec);
            if !errs.is_empty() { return Err(errs.join("；")); }
            // 依赖自引用直接拒（跨任务环在命令层保存时全图检测）
            if let Some(deps) = spec.get("dependencies").and_then(|v| v.as_array()) {
                if deps.iter().any(|d| d.get("task_id").and_then(|v| v.as_str())
                    == Some(self.id.as_str()) && !self.id.is_empty()) {
                    return Err("任务不能依赖自己".into());
                }
            }
        } else if !matches!(action, "sql"|"script"|"transfer"|"check"|"backup"|"remind"|"sync") {
            return Err("定时任务必须选择动作类型（流水线/执行 SQL/脚本/传输/巡检/备份/同步/仅提醒）".into());
        }
        let tz = self.tz_name_eff();
        if !tz.is_empty() && tz.parse::<chrono_tz::Tz>().is_err() {
            return Err(format!("未知时区：{tz}（须为 IANA 名称，如 Asia/Shanghai）"));
        }
        if matches!(action, "sql"|"script") {
            let body = self.payload.get("body").and_then(|v| v.as_str()).unwrap_or("");
            if body.trim().is_empty() { return Err("SQL/脚本内容不能为空".into()); }
        }
        Ok(())
    }
    /// 应用退出后无调度能力（进程内调度），界面必须明示。
    pub const EXIT_NOTE: &'static str = "定时任务由 LmDesk 进程内调度，应用退出后不会执行；下次启动按错过策略处理";
    fn local(&self, ts: i64) -> i64 { ts + i64::from(self.tz_offset_minutes) * 60 }
    fn utc(&self, local: i64) -> i64 { local - i64::from(self.tz_offset_minutes) * 60 }
    /// 严格晚于 after 的下一次执行时间（Unix 秒），含生效窗口/星期过滤。
    pub fn next_run(&self, after: i64) -> Option<i64> {
        if !self.enabled { return None; }
        let sched = self.spec().and_then(|s| s.get("schedule")).cloned()
            .unwrap_or(serde_json::Value::Null);
        let active_from = sched.get("active_from").and_then(|v| v.as_i64()).unwrap_or(0);
        let active_to = sched.get("active_to").and_then(|v| v.as_i64()).unwrap_or(0);
        let weekdays: Vec<i64> = sched.get("weekdays").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
        let mut cursor = after.max(active_from.saturating_sub(1));
        // S16：星期过滤跳跃式找合法日，不再逐次迭代 400 次上限
        // （每分钟任务限定周一、从周日出发，旧实现 400 次耗尽返回 None）。
        // 每轮不合法就把 cursor 跳到下一个合法星期 00:00（任务时区墙钟）前 1 秒，
        // 最多跳 8 轮必然命中或确认无解（如 weekdays 全越界）。
        for _ in 0..16 {
            let t = self.next_run_raw(cursor)?;
            if active_to > 0 && t > active_to { return None; }
            if weekdays.is_empty() { return Some(t); }
            // 按任务时区墙钟星期（0=周日）
            let off = i64::from(self.tz_offset_minutes) * 60;
            let local = t + off;
            let wd = (local.div_euclid(86400) + 4).rem_euclid(7);
            if weekdays.contains(&wd) { return Some(t); }
            // 距下一个合法星期的天数（1..=7）；无合法星期值则无解
            let jump_days = (1..=7i64)
                .find(|d| weekdays.contains(&((wd + d).rem_euclid(7))));
            let Some(jump_days) = jump_days else { return None; };
            let local_day_start = local.div_euclid(86400) * 86400;
            cursor = local_day_start + jump_days * 86400 - off - 1;
            if active_to > 0 && cursor + 1 > active_to { return None; }
        }
        None
    }
    fn next_run_raw(&self, after: i64) -> Option<i64> {
        match self.kind.as_str() {
            "once" => {
                let at = self.run_at();
                if at > after { Some(at) } else { None }
            }
            "cron" => {
                let cron = crate::schedule_logic::parse_cron(&self.cron_expr()).ok()?;
                if let Ok(tz) = self.tz_name_eff().parse::<chrono_tz::Tz>() {
                    use chrono::{LocalResult, TimeZone};
                    // IANA 时区墙钟求解，DST 口径同 daily：不存在顺延、重复取第一次
                    let mut cursor = after;
                    for _ in 0..8 {
                        let local = tz.timestamp_opt(cursor, 0).single()?;
                        let naive_after = local.naive_local().and_utc().timestamp();
                        let naive_next = crate::schedule_logic::cron_next_naive(
                            &cron, naive_after)?;
                        let naive = chrono::NaiveDateTime::from_timestamp_opt(
                            naive_next, 0)?;
                        let cand = match tz.from_local_datetime(&naive) {
                            LocalResult::Single(dt) => dt.timestamp(),
                            LocalResult::Ambiguous(first, _) => first.timestamp(),
                            LocalResult::None => {
                                let mut found = None;
                                for m in 1..=180 {
                                    let n2 = naive + chrono::Duration::minutes(m);
                                    if let LocalResult::Single(dt) =
                                        tz.from_local_datetime(&n2) {
                                        found = Some(dt.timestamp()); break;
                                    }
                                }
                                found?
                            }
                        };
                        if cand > after { return Some(cand); }
                        cursor = cand;
                    }
                    return None;
                }
                let local_after = self.local(after);
                let naive_next = crate::schedule_logic::cron_next_naive(&cron, local_after)?;
                Some(self.utc(naive_next))
            }
            "interval" => {
                if self.interval_minutes == 0 { return None; }
                let step = i64::from(self.interval_minutes) * 60;
                if self.anchor_at > 0 {
                    // 锚点网格：严格晚于 after 的第一个网格点，不随执行耗时漂移。
                    // S16：after 在锚点之前时返回锚点本身（k=0），
                    // 不跳到 anchor+step。
                    let k = ((after - self.anchor_at).div_euclid(step) + 1).max(0);
                    self.anchor_at.checked_add(k.checked_mul(step)?)
                } else { after.checked_add(step) }
            }
            "daily" | "weekly" => {
                if self.hour > 23 || self.minute > 59 || self.weekday > 6 { return None; }
                if let Ok(tz) = self.tz_name_eff().parse::<chrono_tz::Tz>() {
                    // IANA 时区 + 夏令时：按该时区墙钟逐日找候选，
                    // DST 跳变日不存在的墙钟取跳变后首个有效时刻（earliest），
                    // 重复墙钟取第一次（earliest），口径固定可测。
                    use chrono::{Datelike, LocalResult, TimeZone, Timelike};
                    let start = tz.timestamp_opt(after, 0).single()?;
                    for add in 0..9i64 {
                        let date = start.date_naive() + chrono::Duration::days(add);
                        if self.kind == "weekly"
                            && date.weekday().num_days_from_sunday() != self.weekday { continue; }
                        let naive = date.and_hms_opt(self.hour, self.minute, 0)?;
                        let cand = match tz.from_local_datetime(&naive) {
                            LocalResult::Single(dt) => dt,
                            LocalResult::Ambiguous(first, _) => first,
                            LocalResult::None => {
                                // DST 春跳：墙钟不存在，顺延到跳变后 1 小时内首个有效点
                                let mut found = None;
                                for m in 1..=180 {
                                    let n2 = naive + chrono::Duration::minutes(m);
                                    if let LocalResult::Single(dt) = tz.from_local_datetime(&n2) {
                                        found = Some(dt); break;
                                    }
                                }
                                found?
                            }
                        };
                        let ts = cand.timestamp();
                        let _ = cand.hour();
                        if ts > after { return Some(ts); }
                    }
                    return None;
                }
                let local = self.local(after);
                let day_start = local.div_euclid(86400) * 86400;
                let tod = i64::from(self.hour) * 3600 + i64::from(self.minute) * 60;
                // 1970-01-01 为周四：weekday(0=周日) = (days + 4) mod 7
                for add in 0..8i64 {
                    let cand = day_start + add * 86400 + tod;
                    if cand <= local { continue; }
                    if self.kind == "weekly" {
                        let days = cand.div_euclid(86400);
                        if (days + 4).rem_euclid(7) != i64::from(self.weekday) { continue; }
                    }
                    return Some(self.utc(cand));
                }
                None
            }
            _ => None,
        }
    }
    /// (last_run, now] 内错过的执行次数（interval/daily/weekly 均按 next_run 迭代，上限防爆）。
    pub fn missed_count(&self, last_run: i64, now: i64) -> usize {
        let mut count = 0usize; let mut cursor = last_run;
        while count < 1000 {
            match self.next_run(cursor) {
                Some(t) if t <= now => { count += 1; cursor = t; }
                _ => break,
            }
        }
        count
    }
    /// 启动时应补跑次数：skip=0，run_once 至多 1，run_all 全部但上限 100。
    pub fn catchup_runs(&self, last_run: i64, now: i64) -> usize {
        let missed = self.missed_count(last_run, now);
        match self.missed { MissedPolicy::Skip => 0,
            MissedPolicy::RunOnce => missed.min(1), MissedPolicy::RunAll => missed.min(100) }
    }
    pub fn should_start(&self, running_same: usize) -> bool {
        match self.concurrency {
            ConcurrencyPolicy::AllowParallel => true,
            ConcurrencyPolicy::SkipIfRunning | ConcurrencyPolicy::Queue => running_same == 0,
        }
    }
}

const TASK_COLS: &str = "id,kind,title,source,project,asset_id,target,status,\
    progress,started_at,finished_at,error,detail,supports_pause,supports_cancel,\
    supports_retry,is_write,resume_offset,payload,log,attempt,parent_id,schedule_id";
fn task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    Ok(TaskRecord { id: r.get(0)?, kind: r.get(1)?, title: r.get(2)?,
        source: r.get(3)?, project: r.get(4)?, asset_id: r.get(5)?,
        target: r.get(6)?, status: TaskStatus::parse(&r.get::<_, String>(7)?),
        progress: r.get(8)?, started_at: r.get(9)?, finished_at: r.get(10)?,
        error: r.get(11)?, detail: r.get(12)?,
        supports_pause: r.get::<_, i64>(13)? != 0,
        supports_cancel: r.get::<_, i64>(14)? != 0,
        supports_retry: r.get::<_, i64>(15)? != 0,
        is_write: r.get::<_, i64>(16)? != 0, resume_offset: r.get(17)?,
        payload: serde_json::from_str(&r.get::<_, String>(18)?).unwrap_or_default(),
        log: r.get(19)?, attempt: r.get::<_, i64>(20)? as u32,
        parent_id: r.get(21)?, schedule_id: r.get(22)? })
}

/// P12 自动化运行轻量记录：健康/学习/运行中心聚合专用，
/// 不含 log/detail/整 payload（run_detail 仅 latest 查询带回，
/// handling 标量仅分组查询抽取）。
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleRunLight {
    pub id: String,
    pub schedule_id: String,
    pub title: String,
    pub target: String,
    pub status: TaskStatus,
    pub started_at: i64,
    pub finished_at: i64,
    pub error: String,
    pub attempt: u32,
    pub handling: String,
    pub handling_secs: f64,
    pub run_detail: serde_json::Value,
}

fn schedule_run_light_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduleRunLight> {
    Ok(ScheduleRunLight {
        id: r.get(0)?,
        schedule_id: r.get(1)?,
        title: r.get(2)?,
        target: r.get(3)?,
        status: TaskStatus::parse(&r.get::<_, String>(4)?),
        started_at: r.get(5)?,
        finished_at: r.get(6)?,
        error: r.get(7)?,
        attempt: r.get::<_, i64>(8)? as u32,
        handling: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
        handling_secs: r.get::<_, Option<f64>>(10)?.unwrap_or(-1.0),
        run_detail: serde_json::Value::Null,
    })
}

impl AssetStore {
    pub fn task_upsert(&self, task: TaskRecord) -> Result<TaskRecord> {
        Ok(self.task_upsert_inner(task, None, false)?
            .expect("unguarded upsert always writes"))
    }
    /// R10 状态 CAS 写：BEGIN IMMEDIATE 内读现有状态/owner 再写，
    /// 跨进程原子。已落库 Cancelled/Unknown/终态不被内存旧状态
    /// 覆盖；owner 与活跃租约持有者不符（旧 worker）拒绝写。
    /// 返回 None=被 CAS 挡下（调用方不得假装已保存/继续派发）。
    pub fn task_upsert_guarded(&self, task: TaskRecord,
        owner: Option<&str>) -> Result<Option<TaskRecord>> {
        self.task_upsert_inner(task, owner, true)
    }
    fn task_upsert_inner(&self, mut task: TaskRecord,
        owner: Option<&str>, guarded: bool)
        -> Result<Option<TaskRecord>> {
        self.migrate_legacy_secrets()?;
        if task.id.trim().is_empty() { task.id = uuid::Uuid::new_v4().to_string(); }
        task.error = redact_text(&task.error);
        task.detail = redact_text(&task.detail);
        task.log = redact_text(&task.log);
        // S19：UTF-8 边界安全截断，多字节日志不 panic
        task.log = crate::schedule_logic::truncate_utf8_tail(&task.log, 256 * 1024);
        let owner = owner.unwrap_or("").to_string();
        self.immediate_tx(|_| {
            if guarded {
                let existing: Option<(String, String)> = self.conn.query_row(
                    "SELECT status,owner_token FROM task_records WHERE id=?1",
                    params![task.id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?;
                if let Some((status, existing_owner)) = existing {
                    let old = TaskStatus::parse(&status);
                    let terminal_override = matches!(old,
                        TaskStatus::Cancelled | TaskStatus::Unknown)
                        && !matches!(task.status,
                            TaskStatus::Cancelled | TaskStatus::Unknown);
                    let finished_override = old.is_finished()
                        && matches!(task.status, TaskStatus::Queued
                            | TaskStatus::Running | TaskStatus::Paused);
                    if terminal_override || finished_override {
                        return Ok(None);
                    }
                    if !owner.is_empty() && !existing_owner.is_empty()
                        && existing_owner != owner
                        && !matches!(task.status,
                            TaskStatus::Cancelled | TaskStatus::Unknown) {
                        let lease_active: i64 = self.conn.query_row(
                            "SELECT COUNT(*) FROM schedule_active_runs                              WHERE run_id=?1 AND owner_token=?2                                AND lease_until>=?3",
                            params![task.id, existing_owner, now_secs()],
                            |r| r.get(0)).unwrap_or(0);
                        if lease_active > 0 { return Ok(None); }
                    }
                }
            }
            // R03：payload 密钥抽到 task_secrets 加密存，落库只留
            // SecretRef（含 resume.vars 普通名变量）；与记录写入同事务。
            task.payload = self.extract_secrets("task", &task.id,
                &task.payload)?;
            self.conn.execute(
                "INSERT INTO task_records(id,kind,title,source,project,asset_id,target,\
                 status,progress,started_at,finished_at,error,detail,supports_pause,supports_cancel,\
                 supports_retry,is_write,resume_offset,payload,log,attempt,parent_id,schedule_id,owner_token) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24) \
                 ON CONFLICT(id) DO UPDATE SET kind=excluded.kind,title=excluded.title,\
                 source=excluded.source,project=excluded.project,asset_id=excluded.asset_id,\
                 target=excluded.target,status=excluded.status,progress=excluded.progress,\
                 started_at=excluded.started_at,finished_at=excluded.finished_at,\
                 error=excluded.error,detail=excluded.detail,\
                 supports_pause=excluded.supports_pause,\
                 supports_cancel=excluded.supports_cancel,\
                 supports_retry=excluded.supports_retry,is_write=excluded.is_write,\
                 resume_offset=excluded.resume_offset,payload=excluded.payload,\
                 log=excluded.log,attempt=excluded.attempt,\
                 parent_id=excluded.parent_id,schedule_id=excluded.schedule_id,\
                 owner_token=CASE WHEN excluded.owner_token<>'' \
                   THEN excluded.owner_token ELSE task_records.owner_token END",
                params![task.id, task.kind, task.title, task.source, task.project, task.asset_id,
                    task.target, task.status.as_str(), task.progress, task.started_at,
                    task.finished_at, task.error, task.detail, i64::from(task.supports_pause),
                    i64::from(task.supports_cancel), i64::from(task.supports_retry),
                    i64::from(task.is_write), task.resume_offset,
                    serde_json::to_string(&task.payload)?, task.log,
                    i64::from(task.attempt.max(1)), task.parent_id, task.schedule_id,
                    owner])?;
            Ok(Some(task.clone()))
        })
    }
    /// 列表返回引用形态（密钥不进历史/日志/AI 上下文）。
    pub fn task_list(&self, project: Option<&str>, status: Option<&str>, limit: usize)
        -> Result<Vec<TaskRecord>> {
        self.migrate_legacy_secrets()?;
        let limit = if limit == 0 { 200 } else { limit.min(1000) };
        let mut sql = format!("SELECT {TASK_COLS} FROM task_records WHERE 1=1");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(p) = project.map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" AND project=?"); vals.push(p.to_string().into());
        }
        if let Some(s) = status.map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" AND status=?"); vals.push(s.to_string().into());
        }
        sql.push_str(" ORDER BY started_at DESC, rowid DESC LIMIT ?");
        vals.push((limit as i64).into());
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(vals.iter()),
            task_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// A02 诊断任务查询下推：按资产集合 + 状态集合 + 事件时间窗
    /// 在存储层过滤（事件时间=finished_at，缺失时 started_at，
    /// 与失败发生口径一致），不再全局取最新 N 条后内存过滤产生
    /// 假阴性。返回 (窗内行, 窗内总数, 时间未知行, 时间未知总数)；
    /// 时间未知（started/finished 均为 0）单独返回，由调用方标
    /// time_kind=unknown，不混入历史窗。from/to 为秒，0=不限。
    pub fn task_query_window(&self, asset_ids: &[String], statuses: &[&str],
        from_secs: i64, to_secs: i64, limit: usize)
        -> Result<(Vec<TaskRecord>, usize, Vec<TaskRecord>, usize)> {
        self.migrate_legacy_secrets()?;
        crate::audit::ensure_safety_tables(&self.conn)?;
        let limit = if limit == 0 { 20 } else { limit.min(1000) };
        let event = "CASE WHEN finished_at>0 THEN finished_at ELSE started_at END";
        let mut base = String::from(" FROM task_records WHERE 1=1");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if !asset_ids.is_empty() {
            base.push_str(&format!(" AND asset_id IN ({})",
                vec!["?"; asset_ids.len()].join(",")));
            vals.extend(asset_ids.iter().map(|a| a.clone().into()));
        }
        if !statuses.is_empty() {
            base.push_str(&format!(" AND status IN ({})",
                vec!["?"; statuses.len()].join(",")));
            vals.extend(statuses.iter().map(|a| a.to_string().into()));
        }
        // 窗内：事件时间已知且落在 [from,to]
        let mut window_sql = base.clone();
        let mut window_vals = vals.clone();
        window_sql.push_str(&format!(" AND {event}>0"));
        if from_secs > 0 {
            window_sql.push_str(&format!(" AND {event}>=?"));
            window_vals.push(from_secs.into());
        }
        if to_secs > 0 {
            window_sql.push_str(&format!(" AND {event}<=?"));
            window_vals.push(to_secs.into());
        }
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*){window_sql}"),
            rusqlite::params_from_iter(window_vals.iter()), |r| r.get(0))?;
        let mut page_vals = window_vals.clone();
        page_vals.push((limit as i64).into());
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TASK_COLS}{window_sql} ORDER BY {event} DESC, rowid DESC LIMIT ?"))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(page_vals.iter()),
            task_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        // 时间未知单独查，不与窗内混算
        let unknown_sql = format!("{base} AND started_at=0 AND finished_at=0");
        let unknown_total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*){unknown_sql}"),
            rusqlite::params_from_iter(vals.iter()), |r| r.get(0))?;
        let mut unknown_vals = vals;
        unknown_vals.push((limit as i64).into());
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TASK_COLS}{unknown_sql} ORDER BY rowid DESC LIMIT ?"))?;
        let unknown_rows = stmt.query_map(
            rusqlite::params_from_iter(unknown_vals.iter()),
            task_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((rows, total as usize, unknown_rows, unknown_total as usize))
    }
    /// R11 运行中心分页下推：source/schedule_id/status 在 SQL 里
    /// 过滤 + LIMIT/OFFSET + 总数，低频任务不被高频同状态记录挤掉
    /// （旧 all_schedule_runs 每状态取最近 1000 再内存过滤有此病）。
    /// 返回 (本页, 符合条件总数)。
    pub fn schedule_runs_page(&self, schedule_id: Option<&str>,
        status: Option<&str>, limit: usize, offset: usize)
        -> Result<(Vec<TaskRecord>, i64)> {
        self.migrate_legacy_secrets()?;
        let limit = if limit == 0 { 50 } else { limit.min(500) };
        let mut where_sql = String::from("source='schedule'");
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(id) = schedule_id.map(str::trim).filter(|v| !v.is_empty()) {
            where_sql.push_str(" AND schedule_id=?");
            vals.push(id.to_string().into());
        }
        if let Some(st) = status.map(str::trim).filter(|v| !v.is_empty()) {
            where_sql.push_str(" AND status=?");
            vals.push(st.to_string().into());
        }
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM task_records WHERE {where_sql}"),
            rusqlite::params_from_iter(vals.iter()), |r| r.get(0))?;
        let mut page_vals = vals.clone();
        page_vals.push((limit as i64).into());
        page_vals.push((offset as i64).into());
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TASK_COLS} FROM task_records WHERE {where_sql} \
             ORDER BY started_at DESC, rowid DESC LIMIT ? OFFSET ?"))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(page_vals.iter()),
            task_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((rows, total))
    }
    /// P12 每任务最近一条 + 总数：window 函数一次查询
    /// （ROW_NUMBER + COUNT OVER PARTITION），替代运行中心逐任务
    /// schedule_runs_page(1) 的 N 次查询（含各自 COUNT）。
    /// 只取轻量列 + payload 的 run_detail 子树（目标进度/等审批
    /// 判断用），不读 log/detail/整 payload 宽记录。
    /// 返回 (最近一条轻量记录, 该任务运行总数)，按 schedule_id 排序。
    pub fn schedule_latest_runs(&self) -> Result<Vec<(ScheduleRunLight, i64)>> {
        self.migrate_legacy_secrets()?;
        let mut stmt = self.conn.prepare(
            "SELECT id,schedule_id,title,target,status,started_at,finished_at,\
             error,attempt,run_detail,total FROM ( \
               SELECT id,schedule_id,title,target,status,started_at,finished_at,\
                 error,attempt,\
                 json_extract(payload,'$.run_detail') AS run_detail,\
                 COUNT(*) OVER (PARTITION BY schedule_id) AS total,\
                 ROW_NUMBER() OVER (PARTITION BY schedule_id \
                   ORDER BY started_at DESC, rowid DESC) AS rn \
               FROM task_records \
               WHERE source='schedule' AND schedule_id<>'' \
             ) WHERE rn=1 ORDER BY schedule_id")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    ScheduleRunLight {
                        id: r.get(0)?,
                        schedule_id: r.get(1)?,
                        title: r.get(2)?,
                        target: r.get(3)?,
                        status: TaskStatus::parse(&r.get::<_, String>(4)?),
                        started_at: r.get(5)?,
                        finished_at: r.get(6)?,
                        error: r.get(7)?,
                        attempt: r.get::<_, i64>(8)? as u32,
                        handling: String::new(),
                        handling_secs: -1.0,
                        run_detail: r
                            .get::<_, Option<String>>(9)?
                            .and_then(|text| serde_json::from_str(&text).ok())
                            .unwrap_or(serde_json::Value::Null),
                    },
                    r.get::<_, i64>(10)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// P12 每任务最近 N 条轻量记录（健康/学习用）：window 分组
    /// 一次查询替代逐任务查询与全量 clone 分组；不读 log/detail，
    /// payload 只抽 handling 两个标量（学习用），整 payload 不进内存。
    /// 按 schedule_id、started_at DESC 排序，调用方单次遍历分组。
    pub fn schedule_runs_recent_grouped(
        &self,
        per_schedule_limit: usize,
    ) -> Result<Vec<ScheduleRunLight>> {
        self.migrate_legacy_secrets()?;
        let limit = per_schedule_limit.clamp(1, 500) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT id,schedule_id,title,target,status,started_at,finished_at,\
             error,attempt,handling,handling_secs FROM ( \
               SELECT id,schedule_id,title,target,status,started_at,finished_at,\
                 error,attempt,\
                 json_extract(payload,'$.run_detail.handling') AS handling,\
                 json_extract(payload,'$.run_detail.handling_secs') AS handling_secs,\
                 ROW_NUMBER() OVER (PARTITION BY schedule_id \
                   ORDER BY started_at DESC, rowid DESC) AS rn \
               FROM task_records \
               WHERE source='schedule' AND schedule_id<>'' \
             ) WHERE rn<=?1 ORDER BY schedule_id, started_at DESC")?;
        let rows = stmt
            .query_map(params![limit], schedule_run_light_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// P12 运行中心最近运行分页轻量版：只取展示列，不读
    /// payload/log 宽记录；返回 (本页, 总数)。
    pub fn schedule_runs_page_light(
        &self,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<ScheduleRunLight>, i64)> {
        self.migrate_legacy_secrets()?;
        let limit = if limit == 0 { 50 } else { limit.min(500) };
        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM task_records WHERE source='schedule'",
            [],
            |r| r.get(0),
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT id,schedule_id,title,target,status,started_at,finished_at,\
             error,attempt,NULL,NULL FROM task_records \
             WHERE source='schedule' \
             ORDER BY started_at DESC, rowid DESC LIMIT ?1 OFFSET ?2")?;
        let rows = stmt
            .query_map(params![limit as i64, offset as i64], schedule_run_light_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((rows, total))
    }
    /// 按 id 直查（旧实现取最近 1000 条再找，记录多了会误报不存在，
    /// 取消/审批复查都依赖它，必须无上限）。
    pub fn task_get(&self, id: &str) -> Result<Option<TaskRecord>> {
        self.migrate_legacy_secrets()?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TASK_COLS} FROM task_records WHERE id=?1"))?;
        let mut rows = stmt.query_map(params![id], task_row)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }
    /// 审批恢复/重试执行取回：payload SecretRef 还原原值。
    pub fn task_get_resolved(&self, id: &str) -> Result<Option<TaskRecord>> {
        match self.task_get(id)? {
            None => Ok(None),
            Some(mut task) => {
                task.payload = self.resolve_secret_refs(&task.payload)?;
                Ok(Some(task))
            }
        }
    }
    pub fn task_clear_finished(&self) -> Result<usize> {
        self.immediate_tx(|_| {
            // 已结束任务的密钥一并删；仍被未结束任务引用的保留
            self.conn.execute(
                "DELETE FROM task_secrets WHERE owner_kind='task' \
                 AND owner_id IN (SELECT id FROM task_records \
                   WHERE status IN ('completed','partial','failed','cancelled')) \
                 AND NOT EXISTS (SELECT 1 FROM task_records \
                   WHERE status NOT IN ('completed','partial','failed','cancelled') \
                     AND payload LIKE '%' || task_secrets.ref_id || '%')",
                [])?;
            Ok(self.conn.execute(
                "DELETE FROM task_records WHERE status IN ('completed','partial','failed','cancelled')",
                [])?)
        })
    }
    /// 重启核对全部未完成任务并落盘，返回核对后的记录（界面启动时提示）。
    pub fn task_reconcile_on_startup(&self) -> Result<Vec<TaskRecord>> {
        let now = now_secs();
        let mut changed = Vec::new();
        for task in self.task_list(None, None, 1000)? {
            if matches!(task.status, TaskStatus::Running | TaskStatus::Queued) {
                if let Some(saved) = self.task_upsert_guarded(
                    reconcile_task(task, now), None)? {
                    changed.push(saved);
                }
            }
        }
        Ok(changed)
    }
    /// 保存定时任务：payload 标密变量/敏感字段抽到 task_secrets
    /// 加密存，schedules.payload 只留 SecretRef；返回引用形态。
    /// 空值+secret:true 回存保留已有密钥（前端不回显原值）。
    pub fn schedule_upsert(&self, mut schedule: Schedule) -> Result<Schedule> {
        self.migrate_legacy_secrets()?;
        schedule.validate().map_err(CoreError::Invalid)?;
        if schedule.id.trim().is_empty() { schedule.id = uuid::Uuid::new_v4().to_string(); }
        if schedule.anchor_at == 0 { schedule.anchor_at = now_secs(); }
        // spec 里的 cron/run_at/timezone 同步到字段，前端两种写法都认
        if schedule.cron_expr.trim().is_empty() { schedule.cron_expr = schedule.cron_expr(); }
        if schedule.run_at <= 0 { schedule.run_at = schedule.run_at(); }
        if schedule.tz_name.trim().is_empty() { schedule.tz_name = schedule.tz_name_eff(); }
        if schedule.tz_name.trim().is_empty() {
            schedule.tz_offset_minutes = system_tz_offset_minutes();
        } else if let Ok(tz) = schedule.tz_name.trim().parse::<chrono_tz::Tz>() {
            use chrono::{Offset, TimeZone};
            if let Some(dt) = tz.timestamp_opt(now_secs(), 0).single() {
                schedule.tz_offset_minutes = dt.offset().fix().local_minus_utc() / 60;
            }
        }
        schedule.next_run_at = schedule.next_run(now_secs()).unwrap_or(0);
        self.immediate_tx(|_| {
            schedule.payload = self.extract_secrets(
                "schedule", &schedule.id, &schedule.payload)?;
            let payload = serde_json::to_string(&schedule)?;
            self.conn.execute(
                "INSERT OR REPLACE INTO schedules(id,name,kind,payload,enabled,updated_at) \
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![schedule.id, schedule.name, schedule.kind, payload,
                    i64::from(schedule.enabled), now_secs()])?;
            Ok(schedule.clone())
        })
    }
    /// 列表返回引用形态（展示/历史/AI 上下文不见密钥原值）。
    pub fn schedule_list(&self) -> Result<Vec<Schedule>> {
        self.migrate_legacy_secrets()?;
        let mut stmt = self.conn.prepare("SELECT payload FROM schedules ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.iter().map(|p| serde_json::from_str(p).map_err(CoreError::from)).collect()
    }
    pub fn schedule_get_masked(&self, id: &str) -> Result<Option<Schedule>> {
        Ok(self.schedule_list()?.into_iter().find(|x| x.id == id))
    }
    /// 执行入口取回：SecretRef 还原原值；引用缺失明确报错。
    pub fn schedule_get_resolved(&self, id: &str) -> Result<Option<Schedule>> {
        match self.schedule_get_masked(id)? {
            None => Ok(None),
            Some(mut sch) => {
                sch.payload = self.resolve_secret_refs(&sch.payload)?;
                Ok(Some(sch))
            }
        }
    }
    pub fn schedule_list_resolved(&self) -> Result<Vec<Schedule>> {
        self.schedule_list()?.into_iter().map(|mut sch| {
            sch.payload = self.resolve_secret_refs(&sch.payload)?;
            Ok(sch)
        }).collect()
    }
    pub fn schedule_delete(&self, id: &str) -> Result<bool> {
        ensure_safety_tables(&self.conn)?;
        // 密钥与 occurrence 记录保留：回收站恢复/同 id 重建后
        // 仍能取回密钥且已跑 slot 不重跑；彻底清理由回收站过期负责。
        Ok(self.conn.execute("DELETE FROM schedules WHERE id=?1", params![id])? > 0)
    }
    /// BEGIN IMMEDIATE 包裹版本/回收站的读-改-写（S19 事务化）：
    /// 多窗口并发保存/恢复串行化，任一步失败整体回滚不丢副本。
    fn schedule_kv_tx<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.immediate_tx(|_| f(self))
    }
    /// 版本/回收站快照只存引用形态（old 可能是已解析形态）。
    fn masked_schedule(&self, schedule: &Schedule) -> Schedule {
        let mut masked = schedule.clone();
        masked.payload = self.mask_secrets_preview(
            "schedule", &schedule.id, &schedule.payload);
        masked
    }
    fn schedule_kv_obj(&self, key: &str) -> Result<serde_json::Value> {
        Ok(self.guard_state_get(key)?.map(|s| s.value)
            .filter(|v| v.is_object())
            .unwrap_or_else(|| serde_json::json!({})))
    }
    /// 保存前记录旧版本（S19）：version 按最大+1 递增并带 UUID id，
    /// 保留最近 20 条；与传入新版相同则不记录，返回分配的 version。
    pub fn schedule_record_version(&self, old: &Schedule, incoming: &Schedule,
        note: &str) -> Result<Option<u64>> {
        if old.id.trim().is_empty() { return Ok(None); }
        let masked_old = self.masked_schedule(old);
        let masked_incoming = self.masked_schedule(incoming);
        if serde_json::to_string(&masked_old).ok()
            == serde_json::to_string(&masked_incoming).ok() {
            return Ok(None); }
        self.schedule_kv_tx(|st| {
            let mut kv = st.schedule_kv_obj("schedule_versions")?;
            let obj = kv.as_object_mut().expect("kv obj");
            let list = obj.entry(old.id.clone())
                .or_insert_with(|| serde_json::json!([]));
            let arr = list.as_array_mut()
                .ok_or_else(|| CoreError::Invalid("版本记录损坏".into()))?;
            let version = crate::schedule_logic::push_version_entry(arr,
                serde_json::json!({ "at": now_secs(), "note": note,
                    "schedule": serde_json::to_value(&masked_old)? }), 20);
            st.guard_state_set("schedule_versions", kv, None)?;
            Ok(Some(version)) })
    }
    /// 删除前入回收站（S19 事务化），保留最近 50 条，每条带 UUID id。
    pub fn schedule_record_trash(&self, schedule: &Schedule) -> Result<()> {
        let masked = self.masked_schedule(schedule);
        self.schedule_kv_tx(|st| {
            let mut kv = st.schedule_kv_obj("schedule_trash")?;
            let obj = kv.as_object_mut().expect("kv obj");
            let list = obj.entry("items".to_string())
                .or_insert_with(|| serde_json::json!([]));
            let arr = list.as_array_mut()
                .ok_or_else(|| CoreError::Invalid("回收站记录损坏".into()))?;
            arr.push(serde_json::json!({
                "id": uuid::Uuid::new_v4().to_string(),
                "deleted_at": now_secs(),
                "schedule": serde_json::to_value(&masked)? }));
            if arr.len() > 50 { arr.drain(..arr.len() - 50); }
            st.guard_state_set("schedule_trash", kv, None)?;
            Ok(()) })
    }
    /// 从回收站恢复（S19 事务化）：移除条目与 schedule_upsert 同事务，
    /// upsert 失败回滚、回收站副本不丢。无此条目返回 None。
    pub fn schedule_trash_restore_tx(&self, id: &str) -> Result<Option<Schedule>> {
        self.schedule_kv_tx(|st| {
            let mut kv = st.schedule_kv_obj("schedule_trash")?;
            let mut found: Option<Schedule> = None;
            if let Some(arr) = kv.get_mut("items").and_then(|v| v.as_array_mut()) {
                if let Some(pos) = arr.iter().position(|e|
                    e.pointer("/schedule/id").and_then(|v| v.as_str()) == Some(id)) {
                    let entry = arr.remove(pos);
                    found = Some(serde_json::from_value(entry["schedule"].clone())?); } }
            let Some(sch) = found else { return Ok(None); };
            st.guard_state_set("schedule_trash", kv, None)?;
            let saved = st.schedule_upsert(sch)?;
            Ok(Some(saved)) })
    }
}
