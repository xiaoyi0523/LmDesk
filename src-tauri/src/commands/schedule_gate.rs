//! AUTO-02 启动门禁共享件：活跃计数（queued/running/paused）、
//! 排队项内存+KV 持久化、启动决策串行锁、guard_state KV 读写。
//! 从 schedule_exec 拆出（单文件 ≤1000 行规范）。
use crate::*;
use serde_json::{json, Value};
use std::sync::{Mutex as StdMutex, OnceLock};

// ---------- guard_state KV（加密存）共享 ----------
pub(crate) fn kv_read(state: &AppState, key: &str) -> Value {
    with_store_state(state, |st| st.guard_state_get(key).map_err(friendly))
        .ok().flatten().map(|g| g.value).unwrap_or_else(|| json!({})) }
pub(crate) fn kv_write(state: &AppState, key: &str, value: Value) {
    let _ = with_store_state(state, |st| { st.guard_state_set(key, value, None).map_err(friendly).map(|_| ()) }); }
// AUTO-02：防重入必须覆盖 queued（已落库待 jitter/信号量）与 paused
// （等待审批）——只查 running 会在启动窗口内放进第二次触发。
pub(crate) fn active_count(state: &AppState, schedule_id: &str) -> usize {
    ["queued", "running", "paused"].iter().map(|status| {
        with_store_state(state, |st| st.task_list(None, Some(status), 500).map_err(friendly))
            .map(|ts| ts.iter().filter(|t| t.schedule_id == schedule_id).count())
            .unwrap_or(0)
    }).sum() }
/// AUTO-02：排队项 (schedule_id, trigger, extra, queued_at)。
/// 内存队列 + guard_state KV 持久化双写，重启后 trigger_tick 可恢复；
/// 同一任务最多排一项（后续触发合并，不堆积）。
pub(crate) type PendingRun = (String, String, Value, i64);
pub(crate) fn pending_queue() -> &'static StdMutex<Vec<PendingRun>> {
    static Q: OnceLock<StdMutex<Vec<PendingRun>>> = OnceLock::new();
    Q.get_or_init(|| StdMutex::new(Vec::new())) }
const PENDING_QUEUE_KEY: &str = "schedule_pending_queue";
fn persist_pending_queue(state: &AppState) {
    let items: Vec<Value> = pending_queue().lock().map(|q| q.iter().map(|(id, trigger, extra, at)| {
        json!({ "id": id, "trigger": trigger, "extra": extra, "queued_at": at })
    }).collect()).unwrap_or_default();
    kv_write(state, PENDING_QUEUE_KEY, json!({ "items": items })); }
/// 把 KV 里持久化的排队项合并进内存（重启恢复）；按任务 id 去重。
fn merge_persisted_queue(state: &AppState) {
    let raw = kv_read(state, PENDING_QUEUE_KEY);
    let Some(items) = raw.get("items").and_then(|v| v.as_array()) else { return; };
    if let Ok(mut q) = pending_queue().lock() {
        for item in items {
            let id = s(item, "id");
            if id.is_empty() || q.iter().any(|(x, _, _, _)| x == &id) { continue; }
            q.push((id, s(item, "trigger"),
                item.get("extra").cloned().unwrap_or_else(|| json!({})),
                item.get("queued_at").and_then(|v| v.as_i64()).unwrap_or(0))); } } }
/// 入队（同任务已有排队项则合并，不重复排）。返回是否新入队。
pub(crate) fn queue_pending_run(state: &AppState, id: &str, trigger: &str, extra: Value) -> bool {
    merge_persisted_queue(state);
    let added = pending_queue().lock().map(|mut q| {
        if q.iter().any(|(x, _, _, _)| x == id) { false } else {
            q.push((id.to_string(), trigger.to_string(), extra, now_secs())); true }
    }).unwrap_or(false);
    if added { persist_pending_queue(state); }
    added }
/// 取走全部排队项（含重启前持久化的），并清持久化副本。
pub(crate) fn take_pending_queue(state: &AppState) -> Vec<PendingRun> {
    merge_persisted_queue(state);
    let taken = pending_queue().lock()
        .map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    if !taken.is_empty() { persist_pending_queue(state); }
    taken }
/// 禁用/删除任务时清掉其排队项，返回清掉的项数（AUTO-02）。
pub(crate) fn purge_pending_queue(state: &AppState, id: &str) -> usize {
    merge_persisted_queue(state);
    let removed = pending_queue().lock().map(|mut q| {
        let before = q.len();
        q.retain(|(x, _, _, _)| x != id);
        before - q.len()
    }).unwrap_or(0);
    if removed > 0 { persist_pending_queue(state); }
    removed }
/// AUTO-02：启动决策串行化。查重（active_count）与占位（落 queued
/// 任务）必须在同一临界区完成，否则两个同时触发都看到 0 而双跑。
pub(crate) fn start_gate() -> &'static StdMutex<()> {
    static G: OnceLock<StdMutex<()>> = OnceLock::new();
    G.get_or_init(|| StdMutex::new(())) }
