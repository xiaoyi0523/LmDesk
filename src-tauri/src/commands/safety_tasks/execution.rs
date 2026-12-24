use super::*;

pub(super) fn start_schedule_run<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    schedule: &lm_core::Schedule, trigger: &str, scheduled_at: i64)
    -> lm_core::TaskRecord {
    // 大模块：流水线规格走 schedule_exec 引擎（含门禁/策略）；
    // S11 计划时刻随 extra 透传，运行记录可追溯到具体 slot。
    // R10：定时 slot 走 occurrence 原子登记（slot+stub 同事务）。
    if is_pipeline(schedule) {
        let extra = serde_json::json!({ "scheduled_at": scheduled_at,
            "occurrence_key": format!("{}:{scheduled_at}", schedule.id) });
        return if scheduled_at > 0 {
            start_pipeline_run_occurrence(app, state, schedule, trigger,
                extra, scheduled_at)
        } else {
            start_pipeline_run(app, state, schedule, trigger, extra,
                trigger == "manual")
        };
    }
    // 非流水线：先取回密钥的最新 schedule（传入可能是引用形态）
    let resolved = with_store_state(&state, |s| s.schedule_get_resolved(
        &schedule.id).map_err(friendly)).ok().flatten()
        .unwrap_or_else(|| schedule.clone());
    let schedule = &resolved;
    let action = schedule.payload.get("action").and_then(|v| v.as_str())
        .unwrap_or("remind").to_string();
    let mut task = lm_core::TaskRecord::new(&action, &schedule.name);
    task.source = "schedule".into();
    task.schedule_id = schedule.id.clone();
    task.payload = schedule.payload.clone();
    if scheduled_at > 0 {
        if let Some(obj) = task.payload.as_object_mut() {
            obj.insert("scheduled_at".into(),
                serde_json::json!(scheduled_at));
            obj.insert("trigger".into(), serde_json::json!(trigger));
        }
    }
    task.asset_id = schedule.payload.get("target_asset_id")
        .and_then(|v| v.as_str()).unwrap_or("").into();
    task.supports_retry = true;
    task.supports_pause = action == "script";
    task.is_write = matches!(action.as_str(),
        "sql" | "script" | "transfer" | "sync" | "backup");
    task.status = lm_core::TaskStatus::Queued;
    let saved = if scheduled_at > 0 {
        // R10：occurrence + run stub + 租约同事务登记
        let allow_parallel = schedule.concurrency
            == lm_core::task_center::ConcurrencyPolicy::AllowParallel;
        match with_store_state(&state, |s| s.occurrence_register(
            &schedule.id, scheduled_at, "claimed", Some(&task), None,
            process_owner(), RUN_LEASE_SECS, allow_parallel, now_secs())
            .map_err(friendly)) {
            Ok(lm_core::OccurrenceRegister::Claimed) => {
                with_store_state(&state, |s| s.task_get(&task.id)
                    .map_err(friendly)).ok().flatten()
                    .unwrap_or_else(|| task.clone())
            }
            Ok(lm_core::OccurrenceRegister::AlreadyExists {
                status, run_id }) => {
                audit_event(&state, "schedule",
                    "schedule_occurrence_duplicate",
                    lm_core::AuditResult::Cancelled, &schedule.id,
                    &format!("slot {scheduled_at} 已登记（{status}），不重复派发"));
                return with_store_state(&state, |s| s.task_get(&run_id)
                    .map_err(friendly)).ok().flatten()
                    .unwrap_or_else(|| {
                        let mut dup = task.clone();
                        dup.status = lm_core::TaskStatus::Cancelled;
                        dup.error = format!(
                            "同一计划时刻已登记（{status}），不重复执行");
                        dup
                    });
            }
            Ok(lm_core::OccurrenceRegister::ActiveExists(_)) => {
                let mut skipped = task.clone();
                skipped.status = lm_core::TaskStatus::Cancelled;
                skipped.error = "上次未结束，按防重入策略跳过".into();
                skipped.started_at = now_secs();
                skipped.finished_at = now_secs();
                let _ = with_store_state(&state, |s| s.occurrence_register(
                    &schedule.id, scheduled_at, "cancelled",
                    Some(&skipped), None, process_owner(),
                    RUN_LEASE_SECS, true, now_secs()).map_err(friendly));
                return skipped;
            }
            Err(e) => {
                audit_event(&state, "schedule",
                    "schedule_occurrence_failed",
                    lm_core::AuditResult::Failed, &schedule.id,
                    &format!("slot {scheduled_at} 登记失败，未启动：{e}"));
                let mut failed = task.clone();
                failed.status = lm_core::TaskStatus::Cancelled;
                failed.error = format!("occurrence 登记失败，未启动：{e}");
                return failed;
            }
        }
    } else {
        match with_store_state(&state, |s| s.task_upsert(task.clone())
            .map_err(friendly)) {
            Ok(saved) => saved,
            Err(e) => {
                let mut failed = task.clone();
                failed.status = lm_core::TaskStatus::Cancelled;
                failed.error = format!("运行记录落库失败，未启动：{e}");
                return failed;
            }
        }
    };
    let mut updated = schedule.clone();
    updated.last_run_at = now_secs();
    updated.next_run_at = updated.next_run(now_secs()).unwrap_or(0);
    let _ = with_store_state(&state, |s| s.schedule_upsert(updated).map_err(friendly));
    spawn_task_execution(app, state, saved.clone());
    saved
}

/// R10 崩溃恢复：未派发 occurrence 重派（同 stub），已派发
/// 结果未知只审计不重跑，已结束收尾。每 tick 调用。
pub(crate) fn recover_occurrences<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: &AppState) {
    let items = match with_store_state(state, |s| s.occurrence_recover(
        now_secs()).map_err(friendly)) {
        Ok(v) => v,
        Err(e) => {
            audit_event(state, "schedule", "schedule_occurrence_recover_failed",
                lm_core::AuditResult::Failed, "",
                &format!("occurrence 崩溃恢复失败：{e}"));
            return;
        }
    };
    for item in items {
        match item.action.as_str() {
            "redispatch" => {
                let schedule = with_store_state(state, |s| s
                    .schedule_get_masked(&item.schedule_id)
                    .map_err(friendly)).ok().flatten();
                let stub = with_store_state(state, |s| s.task_get(
                    &item.run_id).map_err(friendly)).ok().flatten();
                let (Some(schedule), Some(stub)) = (schedule, stub)
                else {
                    audit_event(state, "schedule",
                        "schedule_occurrence_recover_skip",
                        lm_core::AuditResult::Cancelled, &item.schedule_id,
                        &format!("slot {} 未派发但任务/stub 缺失，未重派",
                            item.scheduled_at));
                    continue;
                };
                if !schedule.enabled {
                    let _ = with_store_state(state, |s| s
                        .occurrence_transition(&item.schedule_id,
                            item.scheduled_at, &["recoverable"],
                            "cancelled", Some("finished"), None)
                        .map_err(friendly));
                    continue;
                }
                audit_event(state, "schedule",
                    "schedule_occurrence_redispatch",
                    lm_core::AuditResult::Unknown, &item.schedule_id,
                    &format!("slot {} 崩溃前未派发，恢复重派",
                        item.scheduled_at));
                if is_pipeline(&schedule) {
                    start_pipeline_run_recovery(app.clone(), state.clone(),
                        &schedule, "recover",
                        serde_json::json!({
                            "scheduled_at": item.scheduled_at,
                            "occurrence_key": format!("{}:{}",
                                item.schedule_id, item.scheduled_at) }),
                        item.scheduled_at, stub);
                } else {
                    // 非流水线：重新 claim 同 stub 后派发
                    let claimed = with_store_state(state, |s| s
                        .occurrence_register(&item.schedule_id,
                            item.scheduled_at, "claimed", Some(&stub),
                            None, process_owner(), RUN_LEASE_SECS,
                            true, now_secs()).map_err(friendly));
                    if matches!(claimed,
                        Ok(lm_core::OccurrenceRegister::Claimed)) {
                        spawn_task_execution(app.clone(), state.clone(),
                            stub);
                    }
                }
            }
            "unknown" => audit_event(state, "schedule",
                "schedule_occurrence_unknown",
                lm_core::AuditResult::Unknown, &item.schedule_id,
                &format!("slot {} 派发后进程退出，结果未知，未自动重跑",
                    item.scheduled_at)),
            _ => {}
        }
    }
}

pub(crate) fn spawn_task_execution<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    task: lm_core::TaskRecord) {
    // 流水线任务重试：按 schedule_id 取原规格真重跑
    if task.payload.get("action").and_then(|v| v.as_str()) == Some("pipeline") {
        let schedule = with_store_state(&state, |s| s.schedule_get_resolved(
            &task.schedule_id).map_err(friendly)).ok().flatten();
        if let Some(schedule) = schedule {
            tauri::async_runtime::spawn(async move {
                execute_pipeline(app, state, task, schedule, "retry".into(),
                    serde_json::json!({}), None, 0, false).await;
            });
            return;
        }
    }
    // 非流水线执行取回密钥（payload 可能是引用形态）
    let mut task = task;
    if let Ok(payload) = with_store_state(&state, |s| s.resolve_secret_refs(
        &task.payload).map_err(friendly)) {
        task.payload = payload;
    }
    tauri::async_runtime::spawn(async move {
        let _ = execute_task(app, state, task).await;
    });
}

pub(super) async fn execute_task<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: AppState,
    mut task: lm_core::TaskRecord) -> Result<(), String> {
    let action = task.payload.get("action").and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    let ctl = register_task_control(&task.id, &action);
    // R10 派发意图先落盘：之后崩溃按 unknown 分类不自动重跑
    let _ = with_store_state(&state, |s| s.occurrence_mark_dispatched(
        &task.id, process_owner()).map_err(friendly));
    task.status = lm_core::TaskStatus::Running;
    if task.started_at == 0 { task.started_at = now_secs(); }
    if save_task(&state, &task).is_err() {
        // 已被取消/未知：不派发
        unregister_task_control(&task.id);
        return Ok(());
    }
    let mut emit_task = task.clone();
    emit_task.payload = lm_core::schedule_logic::strip_secrets(
        &emit_task.payload).0;
    let _ = app.emit("task-updated", &emit_task);
    let timeout = task.payload.get("timeout_secs").and_then(|v| v.as_u64())
        .filter(|t| *t > 0).unwrap_or(600).min(86400);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(timeout),
        run_action(&app, &state, &task, &ctl)).await;
    unregister_task_control(&task.id);
    if ctl.cancel.load(Ordering::SeqCst) {
        if let Ok(Some(cur)) = with_store_state(&state,
            |s| s.task_get(&task.id).map_err(friendly)) {
            if matches!(cur.status, lm_core::TaskStatus::Cancelled
                | lm_core::TaskStatus::Unknown) {
                return Ok(());
            }
        }
    }
    task.finished_at = now_secs();
    match result {
        Ok(Ok(log)) => {
            task.status = lm_core::TaskStatus::Completed;
            task.progress = 1.0;
            task.log = log;
        }
        Ok(Err(e)) => {
            task.status = lm_core::TaskStatus::Failed;
            task.error = e;
        }
        Err(_) => {
            task.status = if task.is_write {
                lm_core::TaskStatus::Unknown
            } else { lm_core::TaskStatus::Failed };
            task.error = format!("执行超时（{timeout} 秒）{}", if task.is_write {
                "，写入结果未知请核对" } else { "" });
            if let Some(pid) = ctl.pid.lock().ok().and_then(|p| *p) {
                let _ = signal_pid(pid, "-TERM");
            }
        }
    }
    let _ = save_task(&state, &task);
    let _ = with_store_state(&state, |s| s.occurrence_finish(
        &task.id, task.status.as_str()).map_err(friendly));
    release_run_lease(&state, &task.id);
    let mut emit_task = task.clone();
    emit_task.payload = lm_core::schedule_logic::strip_secrets(
        &emit_task.payload).0;
    let _ = app.emit("task-updated", &emit_task);
    audit_event(&state, "task", "task_execute",
        match task.status {
            lm_core::TaskStatus::Completed => lm_core::AuditResult::Completed,
            lm_core::TaskStatus::Unknown => lm_core::AuditResult::Unknown,
            _ => lm_core::AuditResult::Failed,
        },
        &task.id, &format!("任务「{}」{}：{}", task.title,
            task.status.label(), task.error));
    if task.status == lm_core::TaskStatus::Failed {
        let notify = task.payload.get("notify_on_failure")
            .and_then(|v| v.as_bool()).unwrap_or(true);
        if notify {
            let _ = app.emit("task-failed", serde_json::json!({
                "id": task.id, "title": task.title, "error": task.error }));
            let _ = webhook_notify(&state, &serde_json::json!({
                "event": "task_failed", "title": task.title,
                "error": lm_core::guard::redact_str(&task.error),
                "task_id": task.id, "at": now_secs() })).await;
        }
    }
    Ok(())
}

pub(super) fn find_asset(state: &AppState, payload: &serde_json::Value)
    -> Result<Asset, String> {
    let id = payload.get("target_asset_id").and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    if id.is_empty() { return Err("未选择目标连接".into()); }
    let assets = with_store_state(state, |s| s.list(None).map_err(friendly))?;
    assets.into_iter().find(|a| lm_core::safety::normalize_id(&a.id)
        == lm_core::safety::normalize_id(&id))
        .ok_or_else(|| format!("目标连接不存在：{id}"))
}

pub(super) async fn run_action<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState,
    task: &lm_core::TaskRecord, ctl: &Arc<TaskControl>)
    -> Result<String, String> {
    let payload = &task.payload;
    let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
    match action {
        "remind" => {
            let _ = app.emit("schedule-remind", serde_json::json!({
                "title": task.title, "task_id": task.id }));
            Ok("已发送提醒".into())
        }
        "sql" => {
            let asset = find_asset(state, payload)?;
            let body = payload.get("body").and_then(|v| v.as_str()).unwrap_or("");
            let env = lm_core::safety::env_of_extra(&asset.extra);
            if lm_ai::tools::sql_is_write(body) && env.needs_protection()
                && payload.get("preauthorized").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!(
                    "目标「{}」为{}环境，写 SQL 定时执行需创建时预授权确认，未执行",
                    asset.name, env.label()));
            }
            let driver = driver_for(asset.kind)?;
            let params = resolve_db_params(state, &asset).await?;
            let results = driver.execute(&params, body).await.map_err(friendly)?;
            let summary: Vec<String> = results.iter().map(|r| {
                format!("返回 {} 行，影响 {} 行{}", r.rows.len(), r.affected,
                    if r.truncated { "（已截断）" } else { "" })
            }).collect();
            Ok(lm_core::guard::redact_str(&summary.join("；")))
        }
        "script" => run_script(payload, ctl).await,
        "transfer" => {
            let asset = find_asset(state, payload)?;
            let local = payload.get("local_path").and_then(|v| v.as_str())
                .unwrap_or("").to_string();
            let remote = payload.get("remote_path").and_then(|v| v.as_str())
                .unwrap_or("").to_string();
            if local.is_empty() || remote.is_empty() {
                return Err("传输任务须填本地与远端路径".into());
            }
            let direction = payload.get("direction").and_then(|v| v.as_str())
                .unwrap_or("upload");
            let tid = Some(task.id.clone());
            let n = match (asset.kind, direction) {
                (AssetKind::Ssh, "upload") => sftp_upload(
                    app.clone(), app.state::<AppState>(), asset, local, remote.clone(), tid).await?,
                (AssetKind::Ssh, _) => sftp_download(
                    app.clone(), app.state::<AppState>(), asset, remote, local.clone(), tid).await?,
                (AssetKind::Ftp, "upload") => ftp_upload(
                    app.clone(), app.state::<AppState>(), asset, local, remote.clone(), tid).await?,
                (AssetKind::Ftp, _) => ftp_download(
                    app.clone(), app.state::<AppState>(), asset, remote, local.clone(), tid).await?,
                (kind, _) => return Err(format!(
                    "{} 连接不支持文件传输任务", kind.as_str())),
            };
            Ok(format!("传输完成 {n} 字节"))
        }
        "check" => {
            let mut lines = Vec::new();
            if payload.get("target_asset_id").and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty()).unwrap_or(false) {
                let asset = find_asset(state, payload)?;
                let health = health_check_one_state(state, &asset).await?;
                let online = health.status == "online";
                lines.push(format!("连接「{}」{}（{}ms）{}", asset.name,
                    if online { "在线" } else { "离线" },
                    health.latency_ms.unwrap_or(0),
                    health.error.clone().unwrap_or_default()));
                if !online { return Err(lines.join("\n")); }
            }
            let thresholds = payload.get("thresholds").cloned()
                .unwrap_or(serde_json::json!({}));
            if !thresholds.as_object().map(|o| o.is_empty()).unwrap_or(true) {
                let monitor = state.monitor.clone();
                let sample = tokio::task::spawn_blocking(move || {
                    monitor.sample_local(lm_monitor::SampleOptions {
                        include_processes: false, ..Default::default() })
                }).await.map_err(friendly)??;
                let mut breaches = Vec::new();
                let mut check = |name: &str, value: f64| {
                    if let Some(limit) = thresholds.get(name).and_then(|v| v.as_f64()) {
                        lines.push(format!("{name} {value:.1}%（阈值 {limit}%）"));
                        if value > limit {
                            breaches.push(format!("{name} {value:.1}% 超过阈值 {limit}%"));
                        }
                    }
                };
                check("cpu", sample.cpu_usage_percent);
                check("memory", sample.memory.used_percent);
                if let Some(disk) = sample.disks.iter()
                    .max_by(|a, b| a.used_percent.partial_cmp(&b.used_percent)
                        .unwrap_or(std::cmp::Ordering::Equal)) {
                    check("disk", disk.used_percent);
                }
                if !breaches.is_empty() {
                    return Err(format!("{}\n{}", lines.join("\n"), breaches.join("；")));
                }
            }
            if lines.is_empty() {
                return Err("巡检任务未配置目标连接或阈值，无可执行项".into());
            }
            Ok(lines.join("\n"))
        }
        "backup" => {
            let dir = payload.get("dir").and_then(|v| v.as_str()).unwrap_or("");
            if dir.trim().is_empty() { return Err("备份任务须填备份目录".into()); }
            let path = backup_to_dir(state, dir)?;
            Ok(format!("连接库已备份到 {path}"))
        }
        "sync" => {
            let items_raw = payload.get("items").cloned()
                .ok_or("同步任务未配置同步项（items），请在同步页保存计划后创建")?;
            let items: Vec<lm_db::sync::SyncItem> = serde_json::from_value(items_raw)
                .map_err(|e| format!("同步项格式无效：{e}"))?;
            if items.is_empty() { return Err("同步项为空，未执行".into()); }
            let asset = find_asset(state, payload)?;
            let env = lm_core::safety::env_of_extra(&asset.extra);
            if env.needs_protection()
                && payload.get("preauthorized").and_then(|v| v.as_bool()) != Some(true) {
                return Err(format!("目标「{}」为{}环境，同步写入需预授权确认",
                    asset.name, env.label()));
            }
            let report = db_sync_execute(
                app.clone(), app.state::<AppState>(), asset, items).await?;
            if report.failed.is_empty() {
                Ok(format!("同步完成 {}/{} 项", report.success, report.total))
            } else {
                Err(format!("同步部分失败 {}/{}：{}", report.success, report.total,
                    report.failed.iter().map(|f| f.error.clone())
                        .collect::<Vec<_>>().join("；")))
            }
        }
        other => Err(format!("未知任务动作：{other}")),
    }
}

pub(super) async fn run_script(payload: &serde_json::Value, ctl: &Arc<TaskControl>)
    -> Result<String, String> {
    let body = payload.get("body").and_then(|v| v.as_str()).unwrap_or("");
    if body.trim().is_empty() { return Err("脚本内容不能为空".into()); }
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", body]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", body]);
        c
    };
    cmd.env_clear();
    for key in ["PATH", "HOME", "USER", "LANG", "TERM", "SHELL", "TMPDIR", "TZ",
                "SystemRoot", "windir", "ComSpec", "PATHEXT"] {
        if let Ok(v) = std::env::var(key) { cmd.env(key, v); }
    }
    if let Some(cwd) = payload.get("cwd").and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty()) {
        cmd.current_dir(cwd);
    }
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动脚本失败：{e}"))?;
    if let Some(pid) = child.id() {
        if let Ok(mut p) = ctl.pid.lock() { *p = Some(pid); }
    }
    let cancel = ctl.cancel.clone();
    let output = tokio::select! {
        out = child.wait_with_output() => out.map_err(friendly)?,
        _ = async {
            while !cancel.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        } => return Err("脚本已取消".into()),
    };
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    if !err.trim().is_empty() {
        log.push_str("\n[stderr]\n");
        log.push_str(&err);
    }
    let log = lm_core::guard::redact_str(&log);
    if output.status.success() {
        Ok(if log.trim().is_empty() { "脚本执行成功（无输出）".into() } else { log })
    } else {
        Err(format!("脚本退出码 {:?}\n{}", output.status.code(), log))
    }
}
