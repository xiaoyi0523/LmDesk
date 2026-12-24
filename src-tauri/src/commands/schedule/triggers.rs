use super::*;

// ---------- 触发器运行时 ----------
/// 触发状态每次读最新落盘值，不再用进程内缓存整份覆盖（S13）：
/// 缓存旧值 + 尾部整份 save 会把 fire_trigger 刚写的 cooldown
/// 和其他键的更新一起抹掉。写一律走 update_schedule_state 的
/// CAS 按键更新。
pub(crate) fn trigger_state(state: &AppState) -> Value {
    kv_read(state, "schedule_state") }
pub(super) fn fire_trigger<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, schedule: &lm_core::Schedule, trigger_name: &str, cfg: &Value,
    extra: Value) -> bool {
    if !schedule.enabled { return false; }
    let cooldown = cfg.get("cooldown_sec").and_then(|v| v.as_i64()).unwrap_or(60);
    if cooldown > 0 {
        // cooldown 检查与登记在同一次 CAS 更新里原子完成，
        // 并发触发只有一个能通过；落盘失败不假装已触发
        let now = now_secs();
        let id = schedule.id.clone();
        match update_schedule_state(state, |root| {
            let last = root.pointer(&format!("/cooldown/{id}"))
                .and_then(|v| v.as_i64()).unwrap_or(0);
            if now - last < cooldown { false }
            else {
                set_path_value(root, &["cooldown", &id], json!(now));
                true
            }
        }) {
            Ok(true) => {}
            Ok(false) => return false,
            Err(e) => {
                audit_event(state, "schedule", "schedule_trigger_failed",
                    lm_core::AuditResult::Failed, &schedule.id,
                    &format!("触发器 {trigger_name} cooldown 登记失败，未触发：{e}"));
                return false;
            }
        } }
    audit_event(state, "schedule", "schedule_trigger", lm_core::AuditResult::Completed, &schedule.id,
        &format!("触发器 {trigger_name} 触发任务「{}」", schedule.name));
    start_pipeline_run(app.clone(), state.clone(), schedule, trigger_name, extra, false); true }
// ---------- S13 指标持续阈值 / 心跳状态机（纯函数） ----------
/// Pending(since>0,fired=false) -> Active(fired=true) -> Recovered
/// (回落到迟滞带外才重置)。持续越界满 duration 才 fire 且只
/// fire 一次；旧实现只有首次 edge 能 fire，duration>0 时首次
/// 未满时长、后续 edge=false，永远不触发。
pub(crate) fn metric_step(entry: &Value, value: f64, threshold: f64,
    hysteresis: f64, op: &str, duration: i64, now: i64) -> (Value, bool) {
    metric_step_for(entry, "cpu", value, threshold, hysteresis, op, duration, now) }
/// 场景链阶段 1：指标触发器与监控告警/AlertPanel 共用 lm-core
/// AlertEngine 一份评估（字段 conn/memory/duration_secs 以后端为准），
/// 不再自带第二套状态机。恢复时另发 alert_recovered feed 事件由
/// 调用方处理（见 trigger_tick metric 分支）。
pub(crate) fn metric_step_for(entry: &Value, metric: &str, value: f64,
    threshold: f64, hysteresis: f64, op: &str, duration: i64, now: i64)
    -> (Value, bool) {
    let (next, fire, _recovered) = lm_core::automation_alert::metric_trigger_step(
        entry, metric, value, threshold, hysteresis, op, duration, now);
    (next, fire) }
/// 心跳：last_ping=0（从未 ping）时首次见到先登记 registered_at
/// 起始点，之后超过 interval 仍无 ping 才超时触发一次；旧实现
/// last_ping=0 永不判超时。返回 (需落盘的新状态, 是否触发)。
pub(crate) fn heartbeat_step(hb: &Value, now: i64, interval: i64)
    -> (Option<Value>, bool) {
    let last_ping = hb["last_ping"].as_i64().unwrap_or(0);
    let alerted = hb["alerted_for"].as_i64().unwrap_or(0);
    let registered = hb["registered_at"].as_i64().unwrap_or(0);
    if last_ping > 0 {
        if now - last_ping > interval && alerted != last_ping {
            return (Some(json!({ "last_ping": last_ping,
                "alerted_for": last_ping, "registered_at": registered })),
                true);
        }
        return (None, false);
    }
    if registered <= 0 {
        return (Some(json!({ "last_ping": 0, "alerted_for": 0,
            "registered_at": now })), false);
    }
    if now - registered > interval && alerted != registered {
        return (Some(json!({ "last_ping": 0, "alerted_for": registered,
            "registered_at": registered })), true);
    }
    (None, false) }
/// 连接状态迁移是否触发：同 asset 多任务共用同一 prev 判断
/// （扇出），状态推进在全部任务判断完后统一做。
pub(crate) fn conn_transition_fires(prev: &str, status: &str,
    on: &str) -> bool {
    !prev.is_empty() && prev != status && status == on }
// ---------- S17 队列 ack/release 失败感知 + dead-letter ----------
pub(crate) const QUEUE_MAX_FAILURES: i64 = 30;
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum QueueOutcome { Ack, Release, DeadLetter }
/// 启动结果分类：已排队/持久化或读取失败留队列重试（失败次数
/// 达上限进 dead-letter），策略性跳过（禁用/维护/配额等）才 ack。
pub(crate) fn queue_start_outcome(status: lm_core::TaskStatus,
    error: &str, failures: i64) -> QueueOutcome {
    if status != lm_core::TaskStatus::Cancelled {
        return QueueOutcome::Ack;
    }
    let retryable = error.contains("已排队等待")
        || error.contains("持久化失败")
        || error.contains("读取任务状态失败")
        || error.contains("防重入状态读取失败");
    if !retryable { return QueueOutcome::Ack; }
    if error.contains("已排队等待") { return QueueOutcome::Release; }
    if failures >= QUEUE_MAX_FAILURES {
        QueueOutcome::DeadLetter
    } else { QueueOutcome::Release } }
pub(super) fn ack_pending_checked(state: &AppState, item: &lm_core::QueuedScheduleRun)
    -> Result<bool, String> {
    with_store_state(state, |st| {
        st.schedule_queue_ack(&item.schedule_id, &item.claim_token)
            .map_err(friendly) }) }
pub(super) fn release_pending_checked(state: &AppState,
    item: &lm_core::QueuedScheduleRun) -> Result<bool, String> {
    with_store_state(state, |st| {
        st.schedule_queue_release(&item.schedule_id, &item.claim_token)
            .map_err(friendly) }) }
/// ack 失败必须感知：审计留痕，行还在库里靠租约过期重领，
/// 不能假装已消费。Ok(false)=令牌已失效（别人重领）同样留痕。
pub(super) fn ack_or_audit(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    match ack_pending_checked(state, item) {
        Ok(true) => {
            let _ = state_set_path(state,
                &["queue_failures", &item.schedule_id], json!(0));
        }
        Ok(false) => audit_event(state, "schedule",
            "schedule_queue_ack_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            "排队项 ack 未生效（领取令牌已失效），将靠租约过期重领核对"),
        Err(e) => audit_event(state, "schedule",
            "schedule_queue_ack_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            &format!("排队项 ack 失败，保留待租约过期重领：{e}")),
    } }
pub(super) fn release_or_audit(state: &AppState, item: &lm_core::QueuedScheduleRun) {
    match release_pending_checked(state, item) {
        Ok(true) => {}
        Ok(false) => audit_event(state, "schedule",
            "schedule_queue_release_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            "排队项 release 未生效（领取令牌已失效），将靠租约过期重领"),
        Err(e) => audit_event(state, "schedule",
            "schedule_queue_release_failed", lm_core::AuditResult::Failed,
            &item.schedule_id,
            &format!("排队项 release 失败，保留待租约过期重领：{e}")),
    } }
/// 记一次队列处理失败并返回累计次数（持久化，重启不归零）。
pub(super) fn bump_queue_failure(state: &AppState, schedule_id: &str) -> i64 {
    let id = schedule_id.to_string();
    update_schedule_state(state, |root| {
        let n = root.pointer(&format!("/queue_failures/{id}"))
            .and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        set_path_value(root, &["queue_failures", &id], json!(n));
        n
    }).unwrap_or(1) }
/// 进 dead-letter：先落标记（原因/次数/时间）成功才 ack，
/// 标记失败则 release 保留，不静默丢弃。
pub(super) fn dead_letter_or_release(state: &AppState,
    item: &lm_core::QueuedScheduleRun, reason: &str, failures: i64) {
    let mark = state_set_path(state, &["dead_letter", &item.schedule_id],
        json!({ "reason": reason, "failures": failures, "at": now_secs(),
            "trigger": item.trigger, "queued_at": item.queued_at }));
    match mark {
        Ok(()) => {
            audit_event(state, "schedule", "schedule_queue_dead_letter",
                lm_core::AuditResult::Failed, &item.schedule_id,
                &format!("排队运行连续失败 {failures} 次进 dead-letter：{reason}"));
            ack_or_audit(state, item);
        }
        Err(e) => {
            audit_event(state, "schedule", "schedule_queue_dead_letter",
                lm_core::AuditResult::Failed, &item.schedule_id,
                &format!("dead-letter 标记落盘失败，排队项保留：{e}"));
            release_or_audit(state, item);
        }
    } }
pub(crate) fn fire_feed_event<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState, kind: &str, payload: &Value) -> usize {
    let schedules = with_store_state(state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    let mut fired = 0;
    for sch in schedules.iter().filter(|x| x.enabled && is_pipeline(x)) {
        let spec = spec_of(sch);
        if let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array()) {
            for t in triggers.iter().filter(|t| s(t, "type") == "feed") {
                let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
                let event = s(&cfg, "event");
                if event.is_empty() || event == kind {
                    if fire_trigger(app, state, sch, &format!("feed:{kind}"), &cfg, json!({ "event": payload })) { fired += 1; }
                } } } }
    fired }
pub(super) fn shell_quote_pub(v: &str) -> String { format!("'{}'", v.replace('\'', "'\\''")) }
pub(super) async fn file_signature(state: &AppState, cfg: &Value, path: &str) -> String {
    let asset_id = s(cfg, "asset_id");
    if asset_id.is_empty() {
        let expanded = crate::settings_backend::expand_home(path);
        match std::fs::metadata(&expanded) { Ok(meta) => {
                let mtime = meta.modified().ok() .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()).unwrap_or(0); format!("{mtime}:{}", meta.len()) }
            Err(_) => "missing:0".into(), } } else {
        let assets = with_store_state(state, |st| st.list(None).map_err(friendly)).unwrap_or_default();
        let Some(asset) = assets.into_iter().find(|a|
            lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(&asset_id)) else {
            return "missing-asset:0".into(); };
        match ssh_conn_state(state, &asset).await { Ok(conn) => {
                let cmd = format!( "stat -c '%Y:%s' {} 2>/dev/null || echo missing:0", shell_quote_pub(path));
                conn.exec_command(&cmd).await .map(|o| o.stdout.trim().to_string()) .unwrap_or_else(|_| "error:0".into()) }
            Err(_) => "error:0".into(), } } }
/// 执行器每 tick 调用：排队续跑 + 文件/连接/指标/心跳触发 + webhook 监听。
pub(crate) async fn trigger_tick<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState) {
    // AUTO-02：排队续跑（含重启后从 KV 恢复的排队项）；执行前复查
    // 任务仍存在且未禁用，禁用/删除的排队项直接取消并落审计，
    // 绝不因为「排队时还启用」就跑已禁用的任务。
    // R11 原子领取：行先打租约不删除，启动/丢弃后才 ack；
    // 中途崩溃租约过期自动重领。仍活跃则 release 回队列。
    match claim_pending_queue(&state) {
        Err(e) => audit_event(&state, "schedule", "schedule_queue_claim_failed",
            lm_core::AuditResult::Failed, "",
            &format!("排队项领取失败，本轮未启动排队运行：{e}")),
        Ok(items) => for item in items {
            let (id, trigger, extra) =
                (&item.schedule_id, &item.trigger, item.extra.clone());
            // S17：区分任务真删除（ack）与读取失败（留重试/
            // dead-letter），find_schedule 的 Err 不再一律当删除
            match find_schedule_opt(&state, id) {
                Err(e) => {
                    let failures = bump_queue_failure(&state, id);
                    if failures >= QUEUE_MAX_FAILURES {
                        dead_letter_or_release(&state, &item,
                            &format!("读取任务失败：{e}"), failures);
                    } else {
                        audit_event(&state, "schedule",
                            "schedule_queue_retry",
                            lm_core::AuditResult::Failed, id,
                            &format!("读取任务失败（第 {failures} 次），排队项保留待重试：{e}"));
                        release_or_audit(&state, &item);
                    } }
                Ok(None) => { audit_event(&state, "schedule", "schedule_queue_drop",
                    lm_core::AuditResult::Cancelled, id,
                    "排队运行已取消：任务已被删除");
                    ack_or_audit(&state, &item); }
                Ok(Some(sch)) if !sch.enabled => {
                    audit_event(&state, "schedule", "schedule_queue_drop",
                        lm_core::AuditResult::Cancelled, id,
                        &format!("排队运行已取消：任务「{}」已被禁用", sch.name));
                    ack_or_audit(&state, &item); }
                Ok(Some(sch)) => match active_count(&state, id) {
                    Ok(0) => { let scheduled_at = extra.get("scheduled_at")
                            .and_then(|v| v.as_i64()).unwrap_or(0);
                        let started = if scheduled_at > 0 {
                            start_pipeline_run_occurrence(app.clone(),
                                state.clone(), &sch, trigger, extra,
                                scheduled_at)
                        } else {
                            start_pipeline_run(app.clone(),
                                state.clone(), &sch, trigger, extra, false)
                        };
                        // S17：启动失败（持久化/读取失败）不 ack，
                        // 留队列重试，达上限进 dead-letter；已排队
                        // 等待 release；策略跳过/真启动才 ack
                        let failures = if started.status
                            == lm_core::TaskStatus::Cancelled
                            && !started.error.contains("已排队等待") {
                            bump_queue_failure(&state, id)
                        } else { 0 };
                        match queue_start_outcome(started.status,
                            &started.error, failures) {
                            QueueOutcome::Ack => ack_or_audit(&state, &item),
                            QueueOutcome::Release =>
                                release_or_audit(&state, &item),
                            QueueOutcome::DeadLetter =>
                                dead_letter_or_release(&state, &item,
                                    &started.error, failures),
                        } }
                    Ok(_) => release_or_audit(&state, &item),
                    Err(e) => {
                        let failures = bump_queue_failure(&state, id);
                        if failures >= QUEUE_MAX_FAILURES {
                            dead_letter_or_release(&state, &item,
                                &format!("防重入状态读取失败：{e}"), failures);
                        } else {
                            audit_event(&state, "schedule",
                                "schedule_queue_retry",
                                lm_core::AuditResult::Failed, id,
                                &format!("防重入状态读取失败（第 {failures} 次），排队项保留待重试：{e}"));
                            release_or_audit(&state, &item);
                        } }
                }
            }
        }
    }
    let schedules = with_store_state(&state, |st| st.schedule_list().map_err(friendly)).unwrap_or_default();
    let pipelines: Vec<&lm_core::Schedule> = schedules.iter() .filter(|x| x.enabled && is_pipeline(x)).collect();
    // S18：无启用流水线也要卸载全部 webhook 监听，不能直接 return
    ensure_webhook_listeners(&app, &state, &pipelines);
    if pipelines.is_empty() { return; }
    // 本 tick 只读快照做判断；写一律按键 CAS 落盘（S13），
    // 不再整份覆盖。本地镜像同步更新供同 tick 后续判断。
    let mut kv = trigger_state(&state);
    let health = with_store_state(&state, |st| st.health_list().map_err(friendly)).unwrap_or_default();
    let has_metric = pipelines.iter().any(|sch| spec_of(sch) .get("triggers").and_then(|v| v.as_array())
        .map(|ts| ts.iter().any(|t| s(t, "type") == "metric"
            || (s(t, "type") == "feed"
                && s(t.get("config").unwrap_or(&Value::Null), "event") == "disk_full")))
        .unwrap_or(false));
    let metric_sample = if has_metric {
        // 采样名额 CAS 领取，多实例只有一个采样
        let now = now_secs();
        let claimed = update_schedule_state(&state, |root| {
            let last = root.pointer("/metric_last_sample")
                .and_then(|v| v.as_i64()).unwrap_or(0);
            if now - last >= 15 {
                set_path_value(root, &["metric_last_sample"], json!(now));
                true
            } else { false }
        }).unwrap_or(false);
        if claimed {
            let monitor = state.monitor.clone(); tokio::task::spawn_blocking(move || monitor.sample_local(
                lm_monitor::SampleOptions { include_processes: false, ..Default::default() })).await.ok().and_then(|r| r.ok())
        } else { None } } else { None };
    // S13 同 asset 多任务扇出：prev 状态本 tick 只读一次，
    // 每个任务都拿同一 prev 判断，循环结束才统一推进状态，
    // 先扫描的任务不再把变化消费掉让后续任务错过
    let mut conn_prev: StdHashMap<String, String> = StdHashMap::new();
    let mut conn_current: StdHashMap<String, String> = StdHashMap::new();
    for sch in &pipelines {
        let spec = spec_of(sch);
        let Some(triggers) = spec.get("triggers").and_then(|v| v.as_array())
        else { continue; };
        for (ti, t) in triggers.iter().enumerate() {
            let cfg = t.get("config").cloned().unwrap_or_else(|| json!({}));
            let key = format!("{}:{ti}", sch.id);
            match s(t, "type").as_str() { "heartbeat" => {
                    let interval = cfg.get("interval_sec") .and_then(|v| v.as_i64()).unwrap_or(3600);
                    let hb = kv.pointer(&format!("/heartbeat/{}", sch.id)) .cloned().unwrap_or(Value::Null);
                    let (new_hb, fire) = heartbeat_step(&hb, now_secs(), interval);
                    if let Some(new_hb) = new_hb {
                        set_path_value(&mut kv, &["heartbeat", &sch.id],
                            new_hb.clone());
                        if let Err(e) = state_set_path(&state,
                            &["heartbeat", &sch.id], new_hb) {
                            audit_event(&state, "schedule",
                                "schedule_trigger_state_failed",
                                lm_core::AuditResult::Failed, &sch.id,
                                &format!("心跳状态落盘失败：{e}"));
                            continue;
                        }
                    }
                    if fire {
                        let last_ping = hb["last_ping"].as_i64().unwrap_or(0);
                        fire_trigger(&app, &state, sch, "heartbeat_timeout", &cfg, json!({ "last_ping": last_ping,
                                "interval_sec": interval })); } }
                "conn" => {
                    let asset_id = s(&cfg, "asset_id");
                    let Some(h) = health.iter().find(|h| h.asset_id == asset_id)
                    else { continue; };
                    let on = { let o = s(&cfg, "on");
                        if o.is_empty() { "offline".into() } else { o } };
                    let prev = conn_prev.entry(asset_id.clone())
                        .or_insert_with(|| kv.pointer(&format!("/conn/{asset_id}"))
                            .and_then(|v| v.as_str()).unwrap_or("").to_string())
                        .clone();
                    conn_current.insert(asset_id.clone(), h.status.clone());
                    if conn_transition_fires(&prev, &h.status, &on) {
                        fire_trigger(&app, &state, sch, &format!("conn:{on}"), &cfg,
                            json!({ "asset_id": asset_id, "status": h.status, "latency_ms": h.latency_ms })); }
                    if on == "latency" {
                        let threshold = cfg.get("threshold_ms") .and_then(|v| v.as_f64()).unwrap_or(1000.0);
                        let hyst = cfg.get("hysteresis_ms") .and_then(|v| v.as_f64()).unwrap_or(100.0);
                        let active = kv.pointer(&format!("/conn_latency/{key}")) .and_then(|v| v.as_bool()).unwrap_or(false);
                        let (edge, new_active) = sl::threshold_edge( h.latency_ms.unwrap_or(0) as f64, threshold, hyst,
                            ">", active);
                        if new_active != active {
                            set_path_value(&mut kv,
                                &["conn_latency", &key], json!(new_active));
                            let _ = state_set_path(&state,
                                &["conn_latency", &key], json!(new_active));
                        }
                        if edge { fire_trigger(&app, &state, sch, "conn:latency", &cfg, json!({ "asset_id": asset_id,
                                    "latency_ms": h.latency_ms })); } } }
                "metric" => {
                    let Some(sample) = &metric_sample else { continue; };
                    let metric = s(&cfg, "metric");
                    let value = match metric.as_str() { "cpu" => sample.cpu_usage_percent,
                        "memory" => sample.memory.used_percent, "disk" => sample.disks.iter()
                            .map(|d| d.used_percent).fold(0.0f64, f64::max), _ => continue, };
                    let threshold = cfg.get("threshold") .and_then(|v| v.as_f64()).unwrap_or(90.0);
                    let hyst = cfg.get("hysteresis") .and_then(|v| v.as_f64()).unwrap_or(5.0);
                    let op = { let o = s(&cfg, "op");
                        if o.is_empty() { ">".into() } else { o } };
                    // 字段以后端 canonical duration_secs 为准，兼容存量 duration_sec
                    let duration = cfg.get("duration_secs")
                        .or_else(|| cfg.get("duration_sec"))
                        .and_then(|v| v.as_i64()).unwrap_or(0);
                    let entry = kv.pointer(&format!("/metric/{key}")) .cloned().unwrap_or_else(|| json!({}));
                    // S13 持续阈值状态机：满时长才触发、只触发一次
                    let (new_entry, fire) = metric_step_for(&entry, &metric, value,
                        threshold, hyst, &op, duration, now_secs());
                    if new_entry != entry {
                        set_path_value(&mut kv, &["metric", &key],
                            new_entry.clone());
                        if let Err(e) = state_set_path(&state,
                            &["metric", &key], new_entry.clone()) {
                            audit_event(&state, "schedule",
                                "schedule_trigger_state_failed",
                                lm_core::AuditResult::Failed, &sch.id,
                                &format!("指标触发状态落盘失败，未触发：{e}"));
                            continue;
                        }
                    }
                    if fire && !fire_trigger(&app, &state, sch, &format!("metric:{metric}"), &cfg,
                            json!({ "metric": metric, "value": value, "threshold": threshold })) {
                        // 被 cooldown 挡下不算已触发，下次采样重试
                        let mut retry = new_entry.clone();
                        retry["fired"] = json!(false);
                        set_path_value(&mut kv, &["metric", &key],
                            retry.clone());
                        let _ = state_set_path(&state,
                            &["metric", &key], retry);
                    } }
                "file" => {
                    let path = s(&cfg, "path");
                    if path.is_empty() { continue; }
                    let poll = cfg.get("poll_secs").and_then(|v| v.as_i64()) .unwrap_or(15).max(5);
                    let entry = kv.pointer(&format!("/file/{key}")) .cloned().unwrap_or_else(|| json!({}));
                    if now_secs() - entry["checked_at"].as_i64().unwrap_or(0)
                        < poll { continue; }
                    let sig = file_signature(&state, &cfg, &path).await;
                    let prev_sig = entry["sig"].as_str().unwrap_or("").to_string();
                    let debounce = cfg.get("debounce_sec") .and_then(|v| v.as_i64()).unwrap_or(5);
                    let pending_since = entry["pending_since"] .as_i64().unwrap_or(0);
                    let mut new_entry = json!({ "sig": sig, "checked_at": now_secs(), "pending_since": pending_since,
                        "over": entry["over"].clone() });
                    let mut fire: Option<&str> = None;
                    if prev_sig.is_empty() {
                        // 首次只记基线
                    } else if sig != prev_sig {
                        if pending_since == 0 { new_entry["pending_since"] = json!(now_secs());
                            new_entry["sig"] = json!(prev_sig); } else if now_secs() - pending_since >= debounce {
                            new_entry["pending_since"] = json!(0); fire = Some("file_change"); } else {
                            new_entry["sig"] = json!(prev_sig); } } else if pending_since > 0
                        && now_secs() - pending_since >= debounce { new_entry["pending_since"] = json!(0);
                        fire = Some("file_change"); }
                    let size_threshold = cfg.get("size_threshold_bytes") .and_then(|v| v.as_u64()).unwrap_or(0);
                    if size_threshold > 0 && fire.is_none() {
                        let size = sig.rsplit(':').next() .and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                        let was_over = entry["over"].as_bool().unwrap_or(false);
                        let over = size > size_threshold; new_entry["over"] = json!(over);
                        if over && !was_over { fire = Some("file_size"); } }
                    set_path_value(&mut kv, &["file", &key],
                        new_entry.clone());
                    if let Err(e) = state_set_path(&state,
                        &["file", &key], new_entry) {
                        audit_event(&state, "schedule",
                            "schedule_trigger_state_failed",
                            lm_core::AuditResult::Failed, &sch.id,
                            &format!("文件触发状态落盘失败，未触发：{e}"));
                        continue;
                    }
                    if let Some(name) = fire {
                        fire_trigger(&app, &state, sch, name, &cfg, json!({ "path": path, "sig": sig })); } }
                "feed" => {
                    // feed 触发器生产者（阶段 0 点火）：task_failed 查
                    // 真失败运行记录（水位去重、排除自身防自循环）；
                    // disk_full 用本机磁盘采样边沿触发。
                    // cert_expiring/bigkey 暂无真信号源，不编造事件。
                    let event = s(&cfg, "event");
                    match event.as_str() {
                        "task_failed" => {
                            let wm = kv.pointer(&format!("/feed_failed/{key}"))
                                .and_then(|v| v.as_i64()).unwrap_or(0);
                            if wm == 0 {
                                // 首次只记水位，不拿历史失败开火
                                let _ = state_set_path(&state,
                                    &["feed_failed", &key], json!(now_secs()));
                                set_path_value(&mut kv,
                                    &["feed_failed", &key], json!(now_secs()));
                            } else {
                                let failed = with_store_state(&state, |st|
                                    st.task_list(None, Some("failed"), 50)
                                        .map_err(friendly))
                                    .unwrap_or_default();
                                let fresh: Vec<_> = failed.iter()
                                    .filter(|r| r.source == "schedule"
                                        && r.schedule_id != sch.id
                                        && r.finished_at > wm)
                                    .collect();
                                if let Some(latest) = fresh.iter()
                                    .max_by_key(|r| r.finished_at) {
                                    let fired = fire_trigger(&app, &state, sch,
                                        "feed:task_failed", &cfg,
                                        json!({ "event": "task_failed",
                                            "run_id": latest.id,
                                            "schedule_id": latest.schedule_id,
                                            "title": latest.title,
                                            "error": latest.error,
                                            "finished_at": latest.finished_at }));
                                    if fired {
                                        let next = latest.finished_at;
                                        let _ = state_set_path(&state,
                                            &["feed_failed", &key], json!(next));
                                        set_path_value(&mut kv,
                                            &["feed_failed", &key], json!(next));
                                    }
                                }
                            }
                        }
                        "disk_full" => {
                            let Some(sample) = &metric_sample else { continue; };
                            let threshold = cfg.get("threshold")
                                .and_then(|v| v.as_f64()).unwrap_or(90.0);
                            let value = sample.disks.iter()
                                .map(|d| d.used_percent)
                                .fold(0.0f64, f64::max);
                            let was = kv.pointer(&format!("/feed_disk/{key}"))
                                .and_then(|v| v.as_bool()).unwrap_or(false);
                            let over = value >= threshold;
                            if over != was {
                                let _ = state_set_path(&state,
                                    &["feed_disk", &key], json!(over));
                                set_path_value(&mut kv,
                                    &["feed_disk", &key], json!(over));
                            }
                            if over && !was {
                                fire_trigger(&app, &state, sch,
                                    "feed:disk_full", &cfg,
                                    json!({ "event": "disk_full",
                                        "used_percent": value,
                                        "threshold": threshold }));
                            }
                        }
                        _ => {}
                    } }
                _ => {} } } }
    // conn 状态在所有任务都判断完后统一推进（扇出不互消费）
    for (asset_id, status) in conn_current {
        if conn_prev.get(&asset_id) != Some(&status) {
            let _ = state_set_path(&state, &["conn", &asset_id],
                json!(status));
        }
    } }
