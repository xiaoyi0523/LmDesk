//! AUTO-01 步骤重试引擎：逐目标结果、仅重试未成功且可重试的
//! 目标、未知写超时不自动重试。从 schedule_exec 拆出
//! （单文件 ≤1000 行规范）。
use crate::*;
use lm_core::schedule_logic as sl;
use serde_json::{json, Map, Value};
use std::collections::HashMap as StdHashMap;
use std::sync::atomic::AtomicBool;

/// 动作执行结果：(输出文本, 提取变量)。
pub(crate) type ActionOut = Result<(String, Map<String, Value>), String>;

// ---------- AUTO-01：逐目标结果 + 仅重试未成功且可重试的目标 ----------
// 旧实现整步超时/失败后重跑全部目标，已成功目标的写操作会被重复
// 执行；超时目标远端是否生效未知，非幂等写不得自动重试。
struct TargetOutcome {
    idx: usize,
    result: Value,
    extracted: Map<String, Value>,
    /// 确认失败（收到明确错误）或未开始执行 → 可重试；
    /// 已开始后超时/异常且非幂等写 → 结果未知，不自动重试。
    retryable: bool,
    started: bool,
}
fn target_label(target: &Value) -> String {
    let l = s(target, "label");
    if l.is_empty() { s(target, "type") } else { l }
}
/// 对 pending 目标执行一轮：每目标独立套步骤截止时间，单目标超时
/// 不丢弃同批已成功目标的结果。
async fn run_targets_once<F, Fut>(
    pending: Vec<(usize, Value)>,
    policies: &Value,
    deadline: tokio::time::Instant,
    timeout: std::time::Duration,
    retry_unknown: bool,
    exec: F,
) -> Vec<TargetOutcome>
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = ActionOut> + Send + 'static,
{
    let concurrency = (u(policies, "concurrency", 4) as usize).clamp(1, 32);
    let batch = u(policies, "batch_size", 0) as usize;
    let rate_qps = policies.get("rate_qps").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let mut outcomes: Vec<TargetOutcome> = Vec::new();
    let chunks: Vec<Vec<(usize, Value)>> = if batch > 0 {
        pending.chunks(batch).map(|c| c.to_vec()).collect()
    } else { vec![pending] };
    for (ci, chunk) in chunks.into_iter().enumerate() {
        if ci > 0 {
            let gap = u(policies, "batch_gap_secs", 1);
            tokio::time::sleep(std::time::Duration::from_secs(gap)).await; }
        let mut set = tokio::task::JoinSet::new();
        for (idx, target) in chunk {
            let (exec, sem) = (exec.clone(), sem.clone());
            set.spawn(async move {
                let label = target_label(&target);
                let t0 = now_secs();
                let started = Arc::new(AtomicBool::new(false));
                let started2 = started.clone();
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    // 已过截止：绝不启动执行（timeout(0) 仍会 poll 一次）
                    return TargetOutcome {
                        idx, extracted: Map::new(), retryable: true, started: false,
                        result: json!({ "target": label, "target_index": idx,
                            "status": "failed", "started_at": t0,
                            "finished_at": now_secs(), "output": "",
                            "timed_out": true,
                            "error": format!("步骤超时（{} 秒）前未开始执行",
                                timeout.as_secs()) }) };
                }
                let fut = async move {
                    if rate_qps > 0.0 && idx > 0 {
                        tokio::time::sleep(std::time::Duration::from_secs_f64(
                            idx as f64 / rate_qps)).await; }
                    let _permit = sem.acquire().await.ok();
                    started2.store(true, std::sync::atomic::Ordering::SeqCst);
                    exec(target).await
                };
                let outcome = tokio::time::timeout(remaining, fut).await;
                let was_started = started.load(std::sync::atomic::Ordering::SeqCst);
                let base = |status: &str, output: String, error: String, timed_out: bool| {
                    json!({ "target": label, "target_index": idx, "status": status,
                        "started_at": t0, "finished_at": now_secs(),
                        "output": output, "error": error, "timed_out": timed_out })
                };
                match outcome {
                    Ok(Ok((output, ext))) => TargetOutcome {
                        idx, extracted: ext, retryable: false, started: true,
                        result: base("success", trunc(&output, 8192), String::new(), false) },
                    Ok(Err(e)) => TargetOutcome {
                        idx, extracted: Map::new(), retryable: true, started: true,
                        result: base("failed", String::new(), trunc(&e, 2048), false) },
                    Err(_) if !was_started => TargetOutcome {
                        // 截止前还没轮到它执行：确认未生效，可安全重试
                        idx, extracted: Map::new(), retryable: true, started: false,
                        result: base("failed", String::new(),
                            format!("步骤超时（{} 秒）前未开始执行", timeout.as_secs()), true) },
                    Err(_) => TargetOutcome {
                        idx, extracted: Map::new(), retryable: retry_unknown, started: true,
                        result: base("failed", String::new(), format!(
                            "步骤超时（{} 秒）已放弃等待，目标是否已生效未知{}",
                            timeout.as_secs(),
                            if retry_unknown { "" } else {
                                "；非幂等写不自动重试，请核对目标状态后手动重跑" }), true) },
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
                        "error": format!("执行任务异常，结果未知未自动重试：{e}") }) }),
            }
        }
    }
    outcomes
}
/// 步骤重试引擎：成功目标永不重跑；每轮只重试「未成功且可重试」
/// 的目标；逐目标记录 attempts。fail_all=true 时任一成功即整步
/// 成功（沿用旧 fail_policy=all 语义，不再重试其余目标）。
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
    let total = targets.len();
    let mut succeeded: StdHashMap<usize, Value> = StdHashMap::new();
    let mut latest: StdHashMap<usize, Value> = StdHashMap::new();
    let mut retryable: StdHashMap<usize, bool> = StdHashMap::new();
    let mut attempts: StdHashMap<usize, u32> = StdHashMap::new();
    let mut extracted_all = Map::new();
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
            pending, policies, deadline, timeout, retry_unknown, exec.clone()).await;
        let mut seen: Vec<usize> = Vec::new();
        for outcome in outcomes {
            if outcome.idx == usize::MAX { continue; }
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
                    "target": target_label(&targets[idx]), "target_index": idx,
                    "status": "failed", "output": "", "timed_out": false,
                    "error": "执行任务异常，结果未知未自动重试，请核对目标状态" }));
            }
        }
        let failed = total - succeeded.len();
        let ok = if fail_all { !succeeded.is_empty() } else { failed == 0 };
        let any_retryable = (0..total).any(|idx| !succeeded.contains_key(&idx)
            && retryable.get(&idx).copied().unwrap_or(false));
        if ok || attempt > retries || !any_retryable { break; }
        tokio::time::sleep(std::time::Duration::from_secs(
            sl::backoff_secs(backoff_base_secs, attempt, 300))).await;
    }
    let failed = total - succeeded.len();
    let ok = if fail_all { !succeeded.is_empty() } else { failed == 0 };
    let all_timed_out = failed > 0 && succeeded.is_empty()
        && latest.values().all(|r| r["timed_out"] == json!(true));
    let status = if failed == 0 { "success" }
        else if !succeeded.is_empty() { "partial" }
        else if all_timed_out { "timeout" } else { "failed" };
    let mut results: Vec<Value> = (0..total).filter_map(|idx| {
        latest.get(&idx).cloned().map(|mut r| {
            r["attempts"] = json!(attempts.get(&idx).copied().unwrap_or(0));
            r["retryable"] = json!(retryable.get(&idx).copied().unwrap_or(false));
            r
        })
    }).collect();
    results.sort_by_key(|r| r["target_index"].as_u64().unwrap_or(u64::MAX));
    (ok, json!({ "status": status, "targets": results, "attempts": attempt }),
        extracted_all)
}
