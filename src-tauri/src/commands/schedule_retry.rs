//! AUTO-01 步骤重试引擎：逐目标结果、仅重试未成功且可重试的
//! 目标、未知写不自动重试。从 schedule_exec 拆出（单文件 ≤1000 行）。
//!
//! R10：失败按生效分类（EffectClass）决定可否重试，不再「凡是
//! Err 一律可重试」——网络断开/收不到远端响应/远端已提交但本地
//! 后续失败都可能返回 Err，不能等同远端明确未执行：
//! - PreDispatchFailure：根本没派发（配置/校验/连接被拒绝等），可重试；
//! - ConfirmedNoEffect：远端明确拒绝且未生效（4xx、预检拦截），可重试；
//! - ConfirmedApplied：已确认生效但后续环节失败，不重试（防重复写）；
//! - UnknownEffect：是否生效未知，非幂等写停住对账，只读/幂等可重试。
//! 限速用共享令牌桶（预约式），不再按原始 idx 延时——第二批/重试
//! 剩下的大 idx 单目标不会白等；批间间隔与令牌等待都受步骤截止约束。
//! 每目标生成稳定幂等键（同一步重试不变），注入 target 与结果，
//! 服务支持时由动作层带上（URL 头/本地环境变量）。
use crate::*;
use lm_core::schedule_logic as sl;
use serde_json::{json, Map, Value};
use std::collections::HashMap as StdHashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex as StdMutex;

/// 失败的生效分类：决定非幂等写能否自动重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectClass {
    PreDispatchFailure,
    ConfirmedNoEffect,
    ConfirmedApplied,
    UnknownEffect,
    /// 派发前被取消（S06）：确认未派发，但绝不自动重试。
    Cancelled,
}
impl EffectClass {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::PreDispatchFailure => "pre_dispatch_failure",
            Self::ConfirmedNoEffect => "confirmed_no_effect",
            Self::ConfirmedApplied => "confirmed_applied",
            Self::UnknownEffect => "unknown_effect",
            Self::Cancelled => "cancelled",
        }
    }
    /// 本身可安全重试（与幂等性无关）。
    fn inherently_retryable(&self) -> bool {
        matches!(self, Self::PreDispatchFailure | Self::ConfirmedNoEffect)
    }
}

/// 动作失败：消息 + 生效分类。裸 String 错误经 From 按消息形态
/// 保守分类（认不出的律 UnknownEffect，宁停住对账不重复写）。
#[derive(Debug, Clone)]
pub(crate) struct ActionFailure {
    pub message: String,
    pub class: EffectClass,
}
impl ActionFailure {
    pub(crate) fn new(message: impl Into<String>, class: EffectClass) -> Self {
        Self { message: message.into(), class }
    }
    pub(crate) fn pre_dispatch(message: impl Into<String>) -> Self {
        Self::new(message, EffectClass::PreDispatchFailure)
    }
    pub(crate) fn no_effect(message: impl Into<String>) -> Self {
        Self::new(message, EffectClass::ConfirmedNoEffect)
    }
    pub(crate) fn applied(message: impl Into<String>) -> Self {
        Self::new(message, EffectClass::ConfirmedApplied)
    }
    pub(crate) fn unknown(message: impl Into<String>) -> Self {
        Self::new(message, EffectClass::UnknownEffect)
    }
    pub(crate) fn cancelled(message: impl Into<String>) -> Self {
        Self::new(message, EffectClass::Cancelled)
    }
}
impl std::fmt::Display for ActionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl From<String> for ActionFailure {
    fn from(message: String) -> Self {
        Self { class: classify_message(&message), message }
    }
}
impl From<&str> for ActionFailure {
    fn from(message: &str) -> Self {
        Self::from(message.to_string())
    }
}

/// 裸错误消息保守分类：只认本引擎自己产出的明确形态。
/// 「未执行/未删除/中止不删」是动作层预检拦截的自证；
/// 配置校验类错误发生在派发前；连接被拒绝意味着请求没送达。
/// 其余（超时、断开、退出码、驱动错误…）一律 UnknownEffect。
pub(crate) fn classify_message(message: &str) -> EffectClass {
    if message.contains("已取消") && message.contains("未派发") {
        return EffectClass::Cancelled;
    }
    const NO_EFFECT: &[&str] = &[
        "未执行", "未删除任何", "中止不删", "未自动删除", "未假装成功",
        "不允许批量清理", "拒绝删除", "已拦截",
    ];
    if NO_EFFECT.iter().any(|p| message.contains(p)) {
        return EffectClass::ConfirmedNoEffect;
    }
    const PRE_DISPATCH: &[&str] = &[
        "须填", "须选择", "未选择", "为空", "未配置", "格式无效",
        "变量渲染失败", "目标缺失", "未知动作", "含非法字符",
        "不支持", "须为", "不能调用自己", "递归深度上限",
        "循环次数上限", "启动命令失败", "连接被拒绝",
        "connection refused", "Connection refused", "方法无效",
        "不存在", "未开启", "已禁用", "超过上限", "预授权",
        "禁删清单", "须填表名", "同步项为空",
    ];
    if PRE_DISPATCH.iter().any(|p| message.contains(p)) {
        return EffectClass::PreDispatchFailure;
    }
    EffectClass::UnknownEffect
}

/// 裸消息失败快捷构造（按消息形态分类，见 classify_message）。
pub(crate) fn fail<T>(message: impl Into<String>) -> Result<T, ActionFailure> {
    Err(ActionFailure::from(message.into()))
}

/// 动作执行结果：(输出文本, 提取变量)。
pub(crate) type ActionOut = Result<(String, Map<String, Value>), ActionFailure>;

/// 取消检查回调（S06）：true = 已取消/状态读不到（保守），
/// 引擎在批次、退避、每目标派发前都查，绝不靠内存标志猜。
pub(crate) type CancelCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// S07 递归副作用分类：不能只看动作名。url 按 method、loop 按
/// 内层、subtask 内部未知一律按写、report/notify/remind 有外部
/// 副作用按写、未知动作按写。只有明确只读才返回 false，
/// 未知结果据此决定能否自动重试。
pub(crate) fn step_is_write(step: &Value) -> bool {
    step_is_write_depth(step, 0)
}
fn step_is_write_depth(step: &Value, depth: u32) -> bool {
    if depth > 8 { return true; }
    let action = s(step, "action");
    let cfg = step.get("config").unwrap_or(&Value::Null);
    match action.as_str() {
        "url" => {
            let m = s(cfg, "method");
            !matches!(m.to_uppercase().as_str(), "" | "GET" | "HEAD" | "OPTIONS")
        }
        "loop" => match cfg.get("step").or_else(|| cfg.get("inner")) {
            Some(inner) => step_is_write_depth(inner, depth + 1),
            None => true,
        },
        // 子任务内部步骤在本层不可见，保守按写（未知不重试）
        "subtask" => true,
        "notify" | "remind" | "report" => true,
        // dns 会写变化检测状态，重跑语义不同，按写
        "dns" => true,
        "sql" => {
            let body = ["sql", "command", "body", "script"].iter()
                .map(|k| s(cfg, k)).find(|x| !x.is_empty()).unwrap_or_default();
            let head = body.trim_start().to_uppercase();
            !(head.starts_with("SELECT") || head.starts_with("SHOW")
                || head.starts_with("DESCRIBE") || head.starts_with("DESC ")
                || head.starts_with("EXPLAIN"))
        }
        "approval" | "condition" | "health" | "check" | "cert_check"
        | "patrol" | "disk_analysis" | "slow_query" | "redis_bigkeys"
        | "port_probe" => false,
        a if sl::is_write_action(a) => true,
        // 未知动作：按有副作用处理
        _ => true,
    }
}

/// S07 下层幂等键区分：loop 每项/子目标从父键确定性派生，
/// 同一步重试轮次不变、不同项不同，服务端可逐项去重。
pub(crate) fn derive_idempotency_key(parent: &str, suffix: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parent.hash(&mut h);
    suffix.hash(&mut h);
    format!("{}-{:016x}", if parent.is_empty() { "lm" } else { parent }, h.finish())
}

/// S10 清理逐批额度：本批最多删 min(batch, max_rows-deleted)。
pub(crate) fn cleanup_batch_limit(deleted: u64, max_rows: u64, batch: u64) -> u64 {
    batch.min(max_rows.saturating_sub(deleted))
}

// ---------- 共享令牌桶限速（预约式） ----------
// 桶容量 = max(1, rate)（允许 1 秒突发），之后按 rate 匀速放行。
// acquire 先算等待再预约未来令牌，多目标并发等待互不抢占；
// 等待会越过步骤截止则不预约、不启动（确认未派发，可重试）。
pub(crate) struct RateLimiter {
    rate_qps: f64,
    capacity: f64,
    state: StdMutex<(f64, tokio::time::Instant)>, // (令牌数, 上次结算时刻)
}
impl RateLimiter {
    pub(crate) fn new(rate_qps: f64) -> Option<Arc<Self>> {
        if rate_qps <= 0.0 || !rate_qps.is_finite() { return None; }
        let capacity = rate_qps.max(1.0);
        Some(Arc::new(Self { rate_qps, capacity,
            state: StdMutex::new((capacity, tokio::time::Instant::now())) }))
    }
    /// 等一个令牌；deadline 前等不到返回 false（未预约、未派发）。
    pub(crate) async fn acquire(&self, deadline: tokio::time::Instant) -> bool {
        let wait = {
            let mut guard = match self.state.lock() {
                Ok(g) => g, Err(e) => e.into_inner(),
            };
            let now = tokio::time::Instant::now();
            let (tokens, last) = *guard;
            // last 可能是未来时刻（已预约队列），从它往后排
            let refilled = if now > last {
                (tokens + now.duration_since(last).as_secs_f64() * self.rate_qps)
                    .min(self.capacity)
            } else { tokens };
            if refilled >= 1.0 {
                *guard = (refilled - 1.0, now.max(last));
                std::time::Duration::ZERO
            } else {
                let deficit_wait = std::time::Duration::from_secs_f64(
                    (1.0 - refilled) / self.rate_qps);
                let slot = last.max(now) + deficit_wait;
                if slot >= deadline { return false; }
                *guard = (0.0, slot);
                slot.saturating_duration_since(now)
            }
        };
        if !wait.is_zero() { tokio::time::sleep(wait).await; }
        tokio::time::Instant::now() < deadline
    }
}

// ---------- AUTO-01：逐目标结果 + 仅重试未成功且可重试的目标 ----------
// 旧实现整步超时/失败后重跑全部目标，已成功目标的写操作会被重复
// 执行；超时目标远端是否生效未知，非幂等写不得自动重试。
struct TargetOutcome {
    idx: usize,
    result: Value,
    extracted: Map<String, Value>,
    retryable: bool,
    started: bool,
}
/// R11 稳定目标身份（不用 label）：asset_id > id >
/// type:host:port:container > local，落盘供运行中心按
/// run_id+target_id 展示，同名不同资产不合并。
fn target_stable_id(target: &Value) -> String {
    lm_core::automation_run::stable_target_id(target)
}
fn target_label(target: &Value) -> String {
    let l = s(target, "label");
    if l.is_empty() { s(target, "type") } else { l }
}
fn is_cancelled(cancel: &Option<CancelCheck>) -> bool {
    cancel.as_ref().map(|c| c()).unwrap_or(false)
}
/// 可取消睡眠（S06 退避/批间隔）：返回 true 表示中途已取消。
pub(crate) async fn sleep_cancellable(
    dur: std::time::Duration, cancel: &Option<CancelCheck>) -> bool {
    let end = tokio::time::Instant::now() + dur;
    loop {
        if is_cancelled(cancel) { return true; }
        let remaining = end.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() { return is_cancelled(cancel); }
        tokio::time::sleep(remaining.min(std::time::Duration::from_millis(100))).await;
    }
}
/// 对 pending 目标执行一轮：每目标独立套步骤截止时间，单目标超时
/// 不丢弃同批已成功目标的结果。limiter 跨批次/跨重试轮共享。
async fn run_targets_once<F, Fut>(
    pending: Vec<(usize, Value)>,
    policies: &Value,
    deadline: tokio::time::Instant,
    timeout: std::time::Duration,
    retry_unknown: bool,
    limiter: Option<Arc<RateLimiter>>,
    cancel: Option<CancelCheck>,
    exec: F,
) -> Vec<TargetOutcome>
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = ActionOut> + Send + 'static,
{
    let concurrency = (u(policies, "concurrency", 4) as usize).clamp(1, 32);
    let batch = u(policies, "batch_size", 0) as usize;
    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let mut outcomes: Vec<TargetOutcome> = Vec::new();
    let chunks: Vec<Vec<(usize, Value)>> = if batch > 0 {
        pending.chunks(batch).map(|c| c.to_vec()).collect()
    } else { vec![pending] };
    for (ci, chunk) in chunks.into_iter().enumerate() {
        if ci > 0 {
            // 批间间隔受截止约束且可取消（S06）：分片等，
            // 取消后本批走未派发分支，绝不继续派发。
            let gap = std::time::Duration::from_secs(u(policies, "batch_gap_secs", 1));
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            sleep_cancellable(gap.min(remaining), &cancel).await;
        }
        let mut set = tokio::task::JoinSet::new();
        for (idx, target) in chunk {
            let (exec, sem, limiter, cancel) =
                (exec.clone(), sem.clone(), limiter.clone(), cancel.clone());
            set.spawn(async move {
                let label = target_label(&target);
                let stable_id = target_stable_id(&target);
                let idem_key = target.get("_idempotency_key")
                    .and_then(|v| v.as_str()).unwrap_or("").to_string();
                let t0 = now_secs();
                let started = Arc::new(AtomicBool::new(false));
                let started2 = started.clone();
                let base = |status: &str, output: String, error: String,
                            timed_out: bool, class: Option<EffectClass>| {
                    json!({ "target": label, "target_id": stable_id,
                        "target_index": idx, "status": status,
                        "started_at": t0, "finished_at": now_secs(),
                        "output": output, "error": error, "timed_out": timed_out,
                        "effect_class": class.map(|c| c.as_str()),
                        "idempotency_key": idem_key })
                };
                if is_cancelled(&cancel) {
                    return TargetOutcome {
                        idx, extracted: Map::new(), retryable: false, started: false,
                        result: base("cancelled", String::new(),
                            "运行已取消，未派发".into(), false,
                            Some(EffectClass::Cancelled)) };
                }
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    // 已过截止：绝不启动执行（timeout(0) 仍会 poll 一次）
                    return TargetOutcome {
                        idx, extracted: Map::new(), retryable: true, started: false,
                        result: base("failed", String::new(), format!(
                            "步骤超时（{} 秒）前未开始执行", timeout.as_secs()),
                            true, Some(EffectClass::PreDispatchFailure)) };
                }
                // fut 返回 None = 限速/取消/截止前未派发
                let cancelled_flag = Arc::new(AtomicBool::new(false));
                let cancelled2 = cancelled_flag.clone();
                let fut = async move {
                    if let Some(limiter) = &limiter {
                        if !limiter.acquire(deadline).await { return None; }
                    }
                    let _permit = sem.acquire().await.ok();
                    if is_cancelled(&cancel) {
                        cancelled2.store(true, std::sync::atomic::Ordering::SeqCst);
                        return None;
                    }
                    if tokio::time::Instant::now() >= deadline { return None; }
                    started2.store(true, std::sync::atomic::Ordering::SeqCst);
                    Some(exec(target).await)
                };
                let outcome = tokio::time::timeout(remaining, fut).await;
                let was_started = started.load(std::sync::atomic::Ordering::SeqCst);
                match outcome {
                    Ok(Some(Ok((output, ext)))) => TargetOutcome {
                        idx, extracted: ext, retryable: false, started: true,
                        result: base("success", trunc(&output, 8192),
                            String::new(), false, Some(EffectClass::ConfirmedApplied)) },
                    Ok(Some(Err(failure))) => {
                        // R10 核心：按生效分类决定重试。未知/已生效的
                        // 非幂等写停住对账；只读/幂等（retry_unknown）
                        // 与明确未生效的失败才自动重试。
                        let retryable = failure.class != EffectClass::Cancelled
                            && (failure.class.inherently_retryable() || retry_unknown);
                        let note = match (failure.class, retryable) {
                            (EffectClass::UnknownEffect, false) =>
                                "；是否已生效未知，非幂等写不自动重试，请核对目标状态后手动重跑",
                            (EffectClass::ConfirmedApplied, false) =>
                                "；已确认生效但后续环节失败，不自动重试以免重复写",
                            _ => "",
                        };
                        TargetOutcome {
                            idx, extracted: Map::new(), retryable, started: true,
                            result: base(
                                if failure.class == EffectClass::Cancelled {
                                    "cancelled" } else { "failed" },
                                String::new(),
                                trunc(&format!("{}{note}", failure.message), 2048),
                                false, Some(failure.class)) }
                    }
                    Ok(None) if cancelled_flag.load(std::sync::atomic::Ordering::SeqCst) =>
                        TargetOutcome {
                            idx, extracted: Map::new(), retryable: false, started: false,
                            result: base("cancelled", String::new(),
                                "运行已取消，未派发".into(), false,
                                Some(EffectClass::Cancelled)) },
                    Ok(None) => TargetOutcome {
                        // 限速/并发排队到截止仍未派发：确认未生效，可重试
                        idx, extracted: Map::new(), retryable: true, started: false,
                        result: base("failed", String::new(), format!(
                            "步骤超时（{} 秒）前未开始执行（限速/并发排队）",
                            timeout.as_secs()), true,
                            Some(EffectClass::PreDispatchFailure)) },
                    Err(_) if !was_started => TargetOutcome {
                        idx, extracted: Map::new(), retryable: true, started: false,
                        result: base("failed", String::new(),
                            format!("步骤超时（{} 秒）前未开始执行", timeout.as_secs()),
                            true, Some(EffectClass::PreDispatchFailure)) },
                    Err(_) => TargetOutcome {
                        idx, extracted: Map::new(), retryable: retry_unknown,
                        started: true,
                        result: base("failed", String::new(), format!(
                            "步骤超时（{} 秒）已放弃等待，目标是否已生效未知{}",
                            timeout.as_secs(),
                            if retry_unknown { "" } else {
                                "；非幂等写不自动重试，请核对目标状态后手动重跑" }),
                            true, Some(EffectClass::UnknownEffect)) },
                }
            });
        }
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(outcome) => outcomes.push(outcome),
                Err(e) => outcomes.push(TargetOutcome {
                    // 执行任务 panic：目标未知、结果未知，不自动重试；
                    // retry 循环会把无结果的目标补记为未知失败。
                    idx: usize::MAX, extracted: Map::new(),
                    retryable: false, started: true,
                    result: json!({ "target": "?", "target_index": Value::Null,
                        "status": "failed", "output": "", "timed_out": false,
                        "effect_class": EffectClass::UnknownEffect.as_str(),
                        "error": format!("执行任务异常，结果未知未自动重试：{e}") }) }),
            }
        }
    }
    outcomes
}
/// 步骤重试引擎：成功目标永不重跑；每轮只重试「未成功且可重试」
/// 的目标；逐目标记录 attempts。fail_all=true（fail_policy=all）
/// 只表示任一成功后不再重试其余目标，S15：只要有目标失败整步
/// 就不标 ok（partial），不许误报成功。
/// retry_unknown=true 表示只读或显式幂等：未知结果也可重试。
pub(crate) async fn run_step_retry<F, Fut>(
    targets: Vec<Value>,
    policies: &Value,
    retries: u32,
    timeout: std::time::Duration,
    backoff_base_secs: u64,
    retry_unknown: bool,
    fail_all: bool,
    exec: F,
) -> (bool, Value, Map<String, Value>)
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = ActionOut> + Send + 'static,
{
    run_step_retry_cancellable(targets, policies, retries, timeout,
        backoff_base_secs, retry_unknown, fail_all, None, exec).await
}
pub(crate) async fn run_step_retry_cancellable<F, Fut>(
    targets: Vec<Value>,
    policies: &Value,
    retries: u32,
    timeout: std::time::Duration,
    backoff_base_secs: u64,
    retry_unknown: bool,
    fail_all: bool,
    cancel: Option<CancelCheck>,
    exec: F,
) -> (bool, Value, Map<String, Value>)
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = ActionOut> + Send + 'static,
{
    // 每目标稳定幂等键：同一步的重试轮次复用同一键，服务支持
    // Idempotency-Key 时可据此去重；键随结果落盘便于对账。
    let targets: Vec<Value> = targets.into_iter().map(|mut t| {
        if let Some(obj) = t.as_object_mut() {
            obj.entry("_idempotency_key".to_string())
                .or_insert_with(|| json!(uuid::Uuid::new_v4().to_string()));
        }
        t
    }).collect();
    let limiter = RateLimiter::new(
        policies.get("rate_qps").and_then(|v| v.as_f64()).unwrap_or(0.0));
    let total = targets.len();
    let mut succeeded: StdHashMap<usize, Value> = StdHashMap::new();
    let mut latest: StdHashMap<usize, Value> = StdHashMap::new();
    let mut retryable: StdHashMap<usize, bool> = StdHashMap::new();
    let mut attempts: StdHashMap<usize, u32> = StdHashMap::new();
    let mut extracted_all = Map::new();
    let mut join_errors: Vec<String> = Vec::new();
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let pending: Vec<(usize, Value)> = targets.iter().enumerate()
            .filter(|(idx, _)| !succeeded.contains_key(idx)
                && (attempt == 1 || retryable.get(idx).copied().unwrap_or(false)))
            .map(|(idx, t)| (idx, t.clone())).collect();
        if pending.is_empty() { break; }
        let pending_idx: Vec<usize> = pending.iter().map(|(idx, _)| *idx).collect();
        let deadline = tokio::time::Instant::now() + timeout;
        let outcomes = run_targets_once(
            pending, policies, deadline, timeout, retry_unknown,
            limiter.clone(), cancel.clone(), exec.clone()).await;
        let mut seen: Vec<usize> = Vec::new();
        for outcome in outcomes {
            // S15：JoinSet Err（panic）不忽略，记入 detail 并
            // 由下面无结果目标补记 unknown，整步不得标 ok。
            if outcome.idx == usize::MAX {
                join_errors.push(outcome.result["error"].as_str()
                    .unwrap_or("执行任务异常").to_string());
                continue;
            }
            seen.push(outcome.idx);
            if outcome.started {
                *attempts.entry(outcome.idx).or_insert(0) += 1; }
            retryable.insert(outcome.idx, outcome.retryable);
            if outcome.result["status"] == "success" {
                for (k, v) in outcome.extracted { extracted_all.insert(k, v); }
                succeeded.insert(outcome.idx, outcome.result.clone());
            }
            latest.insert(outcome.idx, outcome.result);
        }
        // 无结果的目标（执行任务 panic）：记未知失败且不自动重试，
        // 避免把可能已生效的写操作再跑一遍。
        for idx in pending_idx {
            if !seen.contains(&idx) && !succeeded.contains_key(&idx) {
                retryable.insert(idx, false);
                latest.insert(idx, json!({
                    "target": target_label(&targets[idx]),
                    "target_id": target_stable_id(&targets[idx]),
                    "target_index": idx,
                    "status": "failed", "output": "", "timed_out": false,
                    "effect_class": EffectClass::UnknownEffect.as_str(),
                    "idempotency_key": targets[idx].get("_idempotency_key")
                        .cloned().unwrap_or(Value::Null),
                    "error": "执行任务异常，结果未知未自动重试，请核对目标状态" }));
            }
        }
        let failed = total - succeeded.len();
        // S15：partial 绝不标 ok；fail_all 仅停止继续重试
        let stop_retry = failed == 0
            || (fail_all && !succeeded.is_empty());
        let any_retryable = (0..total).any(|idx| !succeeded.contains_key(&idx)
            && retryable.get(&idx).copied().unwrap_or(false));
        if stop_retry || attempt > retries || !any_retryable { break; }
        // S06：退避可取消，取消后不再派发下一轮
        if sleep_cancellable(std::time::Duration::from_secs(
            sl::backoff_secs(backoff_base_secs, attempt, 300)), &cancel).await {
            break;
        }
    }
    let failed = total - succeeded.len();
    let ok = failed == 0 && join_errors.is_empty();
    let has_unknown = latest.values().any(|r|
        r["effect_class"] == json!(EffectClass::UnknownEffect.as_str())
            && r["status"] != "success");
    let has_cancelled = latest.values().any(|r| r["status"] == "cancelled");
    let all_timed_out = failed > 0 && succeeded.is_empty()
        && latest.values().all(|r| r["timed_out"] == json!(true));
    // S15：unknown 在步骤级保留（无成功时 status=unknown，
    // 有成功时 partial + has_unknown 标记，任务级据此落 Unknown）
    let status = if failed == 0 { "success" }
        else if !succeeded.is_empty() { "partial" }
        else if has_unknown { "unknown" }
        else if has_cancelled { "cancelled" }
        else if all_timed_out { "timeout" } else { "failed" };
    let mut results: Vec<Value> = (0..total).filter_map(|idx| {
        latest.get(&idx).cloned().map(|mut r| {
            r["attempts"] = json!(attempts.get(&idx).copied().unwrap_or(0));
            r["retryable"] = json!(retryable.get(&idx).copied().unwrap_or(false));
            r
        })
    }).collect();
    results.sort_by_key(|r| r["target_index"].as_u64().unwrap_or(u64::MAX));
    (ok, json!({ "status": status, "targets": results, "attempts": attempt,
        "has_unknown": has_unknown, "has_cancelled": has_cancelled,
        "join_errors": join_errors }),
        extracted_all)
}
