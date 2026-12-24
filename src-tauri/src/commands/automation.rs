//! 自动化中心命令层：动作注册表、DAG 校验/影响预览、运行中心、
//! 后台 Worker 计划、备份校验、告警评估、AI 草稿、团队导出。
//! 纯逻辑在 lm-core automation_* 模块；这里只做状态读取与形状适配，
//! 与前端 api/automation.js 的 invoke 约定一致。AI 草稿只生成草稿，
//! 不自行授权、不直接触发任何执行。
use crate::*;
use lm_core::automation_agent as agent;
use lm_core::automation_alert as alert;
use lm_core::automation_dag::DagSpec;
use lm_core::automation_registry as registry;
use lm_core::automation_team as team;
use lm_core::automation_worker as worker;
use serde_json::{json, Value};

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 35 动作注册表：真实能力/参数/目标兼容/危险等级/支持情况。
#[tauri::command]
pub(crate) fn automation_registry() -> Value {
    let actions: Vec<Value> = registry::registry()
        .into_iter()
        .map(|a| {
            json!({
                "id": a.action, "action": a.action, "label": a.name_zh,
                "group": a.category, "category": a.category,
                "targets": a.target_types, "target_types": a.target_types,
                "needs_asset": a.needs_asset, "readonly": a.read_only,
                "effect": if a.read_only { "read" } else { "write" },
                "danger": a.danger >= 2, "danger_level": a.danger,
                "supported": a.supported,
                "unsupportedReason": a.unsupported_reason,
                "limitations": a.limitations,
                "params": a.params.iter().map(|p| json!({
                    "name": p.name, "type": p.ty.label(),
                    "required": p.required, "desc": p.desc,
                    "aliases": p.aliases,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "actions": actions, "count": actions.len() })
}

/// DAG 校验：环/孤儿/汇合/并行层/审批/回滚/动作参数。
#[tauri::command]
pub(crate) fn automation_validate_dag(dag: Value) -> Result<Value, String> {
    let spec: DagSpec = serde_json::from_value(dag)
        .map_err(|e| format!("DAG 规格解析失败：{e}"))?;
    let v = spec.validate();
    Ok(json!({
        "ok": v.ok(), "errors": v.errors, "warnings": v.warnings,
        "layers": v.layers, "joins": v.joins, "orphans": v.orphans,
        "order": v.layers.iter().flatten().collect::<Vec<_>>(),
        "nodeCount": spec.nodes.len(), "edgeCount": spec.edges.len(),
    }))
}

/// 影响预览：每步只读/写/危险/支持情况 + 校验错误，不执行。
#[tauri::command]
pub(crate) fn automation_preview(spec: Value) -> Value {
    let steps: Vec<Value> = if let Some(nodes) = spec.get("nodes").and_then(|v| v.as_array()) {
        nodes.clone()
    } else {
        spec.get("steps").and_then(|v| v.as_array()).cloned().unwrap_or_default()
    };
    let mut rows = Vec::new();
    let (mut writes, mut dangers, mut unsupported) = (0usize, 0usize, 0usize);
    for (i, step) in steps.iter().enumerate() {
        let action = step.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let spec_a = registry::action_spec(action);
        let read_only = spec_a.as_ref().map(|a| a.read_only).unwrap_or(false);
        let danger = spec_a.as_ref().map(|a| a.danger).unwrap_or(1);
        let supported = spec_a.as_ref().map(|a| a.supported).unwrap_or(false);
        if !read_only { writes += 1; }
        if danger >= 2 { dangers += 1; }
        if !supported { unsupported += 1; }
        rows.push(json!({
            "id": step.get("id").cloned().unwrap_or_else(|| json!(format!("s{}", i + 1))),
            "action": action,
            "label": spec_a.as_ref().map(|a| a.name_zh).unwrap_or(action),
            "effect": if read_only { "read" } else { "write" },
            "danger": danger >= 2, "danger_level": danger,
            "supported": supported,
            "preview": registry::preview_step(step, step.get("target")),
            "errors": registry::validate_step(step, step.get("target")),
            "note": spec_a.as_ref().map(|a| a.limitations).unwrap_or("未知动作"),
        }));
    }
    json!({ "rows": rows, "writes": writes, "dangers": dangers,
        "unsupported": unsupported })
}

/// 运行中心：最近/下一计划、错过、队列、等审批、待核对、失败、
/// 每目标进度。数据来自真实任务与运行记录，不编造。
#[tauri::command]
pub(crate) fn automation_run_center(state: State<'_, AppState>) -> Result<Value, String> {
    let mut schedules = with_store(&state, |s| s.schedule_list().map_err(friendly))?;
    let runs = all_schedule_runs(state.inner());
    for sch in &mut schedules {
        if let Some(run) = runs.iter().find(|t| t.schedule_id == sch.id) {
            let waiting = run.status == lm_core::TaskStatus::Paused
                && !run.payload.pointer("/run_detail/waiting_approval")
                    .map(|v| v.is_null()).unwrap_or(true);
            sch.last_status = if waiting { "awaiting_approval".into() }
                else { run.status.as_str().into() };
        }
    }
    let now = now_secs();
    let pick = |t: &lm_core::Schedule| json!({
        "id": t.id, "name": t.name, "status": t.last_status,
        "last_run_at": t.last_run_at, "next_run_at": t.next_run_at,
        "enabled": t.enabled,
    });
    let mut by_last: Vec<&lm_core::Schedule> =
        schedules.iter().filter(|t| t.last_run_at > 0).collect();
    by_last.sort_by(|a, b| b.last_run_at.cmp(&a.last_run_at));
    let mut by_next: Vec<&lm_core::Schedule> = schedules.iter()
        .filter(|t| t.enabled && t.next_run_at > 0).collect();
    by_next.sort_by(|a, b| a.next_run_at.cmp(&b.next_run_at));
    let by_status = |names: &[&str]| -> Vec<Value> {
        schedules.iter().filter(|t| names.contains(&t.last_status.as_str()))
            .map(&pick).collect()
    };
    // 每目标进度：按 spec.targets 聚合任务数/失败/运行中
    let mut targets: Vec<Value> = Vec::new();
    for t in &schedules {
        let list = t.spec()
            .and_then(|s| s.get("targets")).and_then(|v| v.as_array())
            .cloned().unwrap_or_default();
        for tg in list {
            let key = tg.get("label").and_then(|v| v.as_str())
                .or_else(|| tg.get("host").and_then(|v| v.as_str()))
                .or_else(|| tg.get("type").and_then(|v| v.as_str()))
                .unwrap_or("本机").to_string();
            let row = match targets.iter_mut().find(|r| r["target"] == json!(key)) {
                Some(r) => r,
                None => {
                    targets.push(json!({"target": key, "total": 0,
                        "failed": 0, "running": 0}));
                    targets.last_mut().unwrap()
                }
            };
            row["total"] = json!(row["total"].as_i64().unwrap_or(0) + 1);
            if matches!(t.last_status.as_str(), "failed" | "partial") {
                row["failed"] = json!(row["failed"].as_i64().unwrap_or(0) + 1);
            }
            if t.last_status == "running" {
                row["running"] = json!(row["running"].as_i64().unwrap_or(0) + 1);
            }
        }
    }
    Ok(json!({
        "recent": by_last.iter().take(8).map(|t| pick(t)).collect::<Vec<_>>(),
        "upcoming": by_next.iter().take(8).map(|t| pick(t)).collect::<Vec<_>>(),
        "missed": by_next.iter().filter(|t| t.next_run_at < now)
            .map(|t| pick(t)).collect::<Vec<_>>(),
        "queue": by_status(&["queued", "running"]),
        "awaitingApproval": by_status(&["awaiting_approval"]),
        "needsReconcile": by_status(&["unknown", "cancelled", "partial"]),
        "failed": by_status(&["failed", "partial", "timeout"]),
        "targetProgress": targets,
        "counts": { "total": schedules.len(),
            "enabled": schedules.iter().filter(|t| t.enabled).count() },
    }))
}

/// 后台 Worker 计划：三平台系统调度单元内容与安装计划（只生成，
/// 不实际安装；关应用可跑，不承诺睡眠运行）。
#[tauri::command]
pub(crate) fn automation_worker_plan(platform: String) -> Value {
    let cfg = worker::WorkerConfig {
        label: "com.lmdesk.worker".into(),
        program: std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "LmDesk".into()),
        args: vec!["--worker".into()],
        workdir: String::new(),
        log_path: String::new(),
        schedule: worker::WorkerSchedule::Interval { secs: 60 },
        schedule_id: String::new(),
    };
    let all = [
        ("macos", "macOS LaunchAgent", worker::WorkerOs::MacOs),
        ("windows", "Windows Task Scheduler", worker::WorkerOs::Windows),
        ("linux", "Linux systemd user service", worker::WorkerOs::Linux),
    ];
    let plans: Vec<Value> = all.iter()
        .filter(|(key, _, _)| platform.is_empty() || *key == platform)
        .map(|(key, name, os)| {
            let plan = worker::install_plan(&cfg, *os);
            json!({
                "platform": key, "name": name,
                "mechanism": name,
                "location": plan.as_ref().map(|p| p.files.first()
                    .map(|f| f.0.clone()).unwrap_or_default()).unwrap_or_default(),
                "files": plan.as_ref().map(|p| p.files.iter()
                    .map(|f| json!({"path": f.0, "content": f.1}))
                    .collect::<Vec<_>>()).unwrap_or_default(),
                "install_commands": plan.as_ref()
                    .map(|p| p.install_commands.clone()).unwrap_or_default(),
                "uninstall_commands": plan.as_ref()
                    .map(|p| p.uninstall_commands.clone()).unwrap_or_default(),
                "note": worker::SLEEP_DISCLAIMER,
            })
        }).collect();
    json!({
        "plans": plans,
        "current": "进程内调度：关闭应用不执行；安装 Worker 后由系统调度拉起，关闭应用仍可跑",
        "sleepNote": worker::SLEEP_DISCLAIMER,
    })
}

/// 备份校验：清单/校验和/加密/保留策略/恢复演练隔离判定。
/// 不以仅生成文件判成功——校验不过明确失败。
#[tauri::command]
pub(crate) fn automation_backup_verify(input: Value) -> Value {
    let exists = input.get("exists").and_then(|v| v.as_bool()).unwrap_or(false);
    let size = input.get("size_bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    let checksum = input.get("checksum").and_then(|v| v.as_str()).unwrap_or("");
    let checksum_ok = input.get("checksum_ok").and_then(|v| v.as_bool()).unwrap_or(true);
    let encrypted = input.get("encrypted").and_then(|v| v.as_bool()).unwrap_or(false);
    let keep_count = input.get("keep_count").and_then(|v| v.as_i64()).unwrap_or(0);
    let keep_days = input.get("keep_days").and_then(|v| v.as_i64()).unwrap_or(0);
    let drill_target = input.get("drill_target").and_then(|v| v.as_str()).unwrap_or("");
    let prod_target = input.get("prod_target").and_then(|v| v.as_str()).unwrap_or("");
    let isolated = drill_target.is_empty() || prod_target.is_empty()
        || drill_target != prod_target;
    let checks = vec![
        json!({"key": "exists", "label": "备份文件存在且非空",
            "ok": exists && size > 0}),
        json!({"key": "checksum", "label": "校验和已记录并比对通过",
            "ok": !checksum.is_empty() && checksum_ok}),
        json!({"key": "encrypted", "label": "备份已加密（或明确标记未加密）",
            "ok": encrypted, "warn": !encrypted}),
        json!({"key": "retention", "label": "保留策略已配置（份数/天数）",
            "ok": keep_count > 0 || keep_days > 0}),
        json!({"key": "drill_isolation", "label": "恢复演练目标与生产隔离",
            "ok": isolated}),
    ];
    let ok = checks.iter().all(|c| c["ok"].as_bool().unwrap_or(false)
        || c["warn"].as_bool().unwrap_or(false));
    json!({ "ok": ok, "checks": checks,
        "note": "校验不过不算备份成功；恢复演练只许打隔离目标，不碰生产" })
}

/// 告警评估：持续阈值/恢复/静默/证据链（纯逻辑引擎）。
#[tauri::command]
pub(crate) fn automation_alert_eval(rule: Value, samples: Value) -> Result<Value, String> {
    let rule: alert::AlertRule = serde_json::from_value(rule)
        .map_err(|e| format!("告警规则解析失败：{e}"))?;
    let samples: Vec<alert::MetricSample> = serde_json::from_value(samples)
        .map_err(|e| format!("指标采样解析失败：{e}"))?;
    let mut engine = alert::AlertEngine::new();
    let mut events = Vec::new();
    for s in &samples {
        if let Some(ev) = engine.ingest(&rule, s) {
            events.push(serde_json::to_value(&ev).unwrap_or(Value::Null));
        }
    }
    let firing = samples.last()
        .map(|s| engine.is_firing(&rule.id, &s.asset_id, &rule.metric))
        .unwrap_or(false);
    Ok(json!({ "events": events, "firing": firing }))
}

/// AI 草稿：自然语言→结构化草稿 + 影响预览。只起草，不授权不执行。
/// known_targets 由前端真传（连接清单）；为空时后端从连接库兜底
/// 读取，不再传空导致目标永远匹配不到。返回形状与前端期望一致：
/// {draft:{name,schedule,cron,nodes,edges,enabled:false,...},preview}。
#[tauri::command]
pub(crate) fn automation_agent_draft(
    state: State<'_, AppState>,
    text: String,
    known_targets: Option<Vec<agent::KnownTarget>>,
) -> Value {
    let mut targets = known_targets.unwrap_or_default();
    if targets.is_empty() {
        if let Ok(assets) = with_store(&state, |s| s.list(None).map_err(friendly)) {
            targets = assets.iter().map(|a| agent::KnownTarget {
                asset_id: a.id.clone(),
                name: a.name.clone(),
                kind: match a.kind {
                    lm_core::AssetKind::Ssh => "ssh",
                    lm_core::AssetKind::Docker => "docker",
                    lm_core::AssetKind::Redis => "redis",
                    lm_core::AssetKind::Ftp => "ftp",
                    lm_core::AssetKind::LocalTerminal => "local",
                    _ => "db",
                }.to_string(),
            }).collect();
        }
    }
    let mut draft = agent::parse_natural(&text, &targets);
    let preview = draft.preview();
    let nodes: Vec<Value> = match &draft.action {
        Some(action) => {
            let spec = registry::action_spec(action);
            vec![json!({
                "id": "n1", "action": action,
                "name": spec.as_ref().map(|s| s.name_zh).unwrap_or(action.as_str()),
                "target_type": spec.as_ref()
                    .and_then(|s| s.target_types.first().copied())
                    .unwrap_or("any"),
                "target_asset_id": draft.target_asset_id,
                "config": draft.config,
                "timeout_secs": 600,
                "approval": spec.as_ref().map(|s| s.danger >= 2).unwrap_or(false),
            })]
        }
        None => Vec::new(),
    };
    json!({
        "draft": {
            "name": text.chars().take(40).collect::<String>(),
            "schedule": if draft.schedule_desc.is_empty() {
                "触发方式待确认".to_string()
            } else { draft.schedule_desc.clone() },
            "cron": draft.cron,
            "nodes": nodes,
            "edges": [],
            "enabled": false,
            "target_asset_id": draft.target_asset_id,
            "target_label": draft.target_label,
            "missing": draft.missing,
            "ambiguities": draft.ambiguities,
            "original_text": draft.original_text,
            "state": draft.state,
        },
        "preview": serde_json::to_value(&preview).unwrap_or(Value::Null),
        "missing": draft.missing,
        "ambiguities": draft.ambiguities,
        "authorized": false,
        "autoExecute": false,
        "note": "AI 只生成草稿：不自行授权、不直接执行，确认后才保存为自动化任务",
    })
}

/// 团队导出：模板版本/变量组 SecretRef/连接重映射/权限/审计包。
/// 导出剥离密钥明文，只留 SecretRef；导入不继承风险授权。
#[tauri::command]
pub(crate) fn automation_team_export(template: Value) -> Value {
    let spec = template.get("spec").cloned().unwrap_or_else(|| template.clone());
    let pkg = team::build_export("local-user", now_secs(), &spec, &[]);
    let mut v = serde_json::to_value(&pkg).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        obj.insert("permissions".into(),
            serde_json::to_value(team::permission_matrix()).unwrap_or(Value::Null));
        obj.insert("note".into(),
            json!("密钥只以 SecretRef 引用导出、不带明文；导入后不继承预授权，连接需重映射后才能启用"));
    }
    v
}

/// 动态学习：按运行历史学成功率/耗时/失败模式/处理习惯，预测下次
/// 风险与耗时（带依据与置信度），预测落库事后验证校准，优化建议
/// 只提议一键采纳不擅自改任务；安静时段（23–7 点）不打扰。
#[tauri::command]
pub(crate) fn automation_learning(state: State<'_, AppState>) -> Result<Value, String> {
    use lm_core::automation_learn as learn;
    let schedules = with_store(&state, |s| s.schedule_list().map_err(friendly))?;
    let runs = all_schedule_runs(state.inner());
    let now = now_secs();
    let tz = lm_core::system_tz_offset_minutes();
    let classify = |err: &str| -> String {
        let e = err.to_ascii_lowercase();
        for (kind, keys) in [
            ("timeout", ["timeout", "timed out", "超时"].as_slice()),
            ("auth", ["auth", "password", "permission", "认证", "密码", "权限"].as_slice()),
            ("network", ["network", "connect", "dns", "网络", "连接"].as_slice()),
            ("disk", ["disk", "no space", "磁盘", "空间"].as_slice()),
            ("sql", ["sql", "syntax", "数据库"].as_slice()),
        ] {
            if keys.iter().any(|k| e.contains(k)) { return kind.into(); }
        }
        "unknown".into()
    };
    // 读校准与待验证预测，验证已到期的
    let (mut calibration, pending) = {
        let root = with_store_state(state.inner(), |st| {
            st.guard_state_get("schedule_state").map_err(friendly)
        })?.map(|g| g.value).unwrap_or_else(|| json!({}));
        let saved = root.pointer("/automation_learning").cloned().unwrap_or_else(|| json!({}));
        let cal: learn::Calibration = serde_json::from_value(
            saved.get("calibration").cloned().unwrap_or(Value::Null)).unwrap_or_default();
        let pending: Vec<learn::Prediction> = serde_json::from_value(
            saved.get("pending").cloned().unwrap_or(Value::Null)).unwrap_or_default();
        (cal, pending)
    };
    let mut still_pending = Vec::new();
    for pred in pending {
        // 预测的下次运行之后已有实际运行记录则验证
        let actual = runs.iter()
            .filter(|r| r.schedule_id == pred.schedule_id
                && r.started_at >= pred.next_run_at - 300
                && r.finished_at > 0)
            .min_by_key(|r| r.started_at);
        match actual {
            Some(r) => {
                let sample = learn::RunSample {
                    schedule_id: r.schedule_id.clone(), started_at: r.started_at,
                    duration_secs: (r.finished_at - r.started_at).max(0) as f64,
                    status: r.status.as_str().into(), target: r.target.clone(),
                    error_kind: classify(&r.error), handling: String::new(),
                    handling_secs: -1.0,
                };
                calibration.verify(&pred, &sample);
            }
            None if pred.next_run_at > now - 7 * 86400 => still_pending.push(pred),
            None => {} // 过期未运行（任务停用等），丢弃不计校准
        }
    }
    let mut tasks = Vec::new();
    let mut new_pending = still_pending;
    for sch in &schedules {
        let samples: Vec<learn::RunSample> = runs.iter()
            .filter(|r| r.schedule_id == sch.id && r.finished_at > 0)
            .map(|r| learn::RunSample {
                schedule_id: r.schedule_id.clone(), started_at: r.started_at,
                duration_secs: (r.finished_at - r.started_at).max(0) as f64,
                status: r.status.as_str().into(), target: r.target.clone(),
                error_kind: classify(&r.error),
                handling: r.payload.pointer("/run_detail/handling")
                    .and_then(|v| v.as_str()).unwrap_or("").into(),
                handling_secs: r.payload.pointer("/run_detail/handling_secs")
                    .and_then(|v| v.as_f64()).unwrap_or(-1.0),
            }).collect();
        if samples.is_empty() { continue; }
        let learning = learn::learn_task(&sch.id, &samples, tz);
        let next = if sch.next_run_at > now { sch.next_run_at } else { now + 3600 };
        let mut prediction = learn::predict_next(&learning, now, next, tz);
        prediction.confidence = calibration.adjusted_confidence(prediction.confidence);
        // 同任务只留最新一条待验证预测
        new_pending.retain(|p| p.schedule_id != sch.id);
        new_pending.push(prediction.clone());
        let current_hour = Some(((now + i64::from(tz) * 60).rem_euclid(86400) / 3600) as u32);
        let suggestions = learn::suggestions(&learning, current_hour);
        tasks.push(json!({
            "id": sch.id, "name": sch.name,
            "learning": serde_json::to_value(&learning).unwrap_or(Value::Null),
            "prediction": serde_json::to_value(&prediction).unwrap_or(Value::Null),
            "suggestions": serde_json::to_value(&suggestions).unwrap_or(Value::Null),
        }));
    }
    let saved = json!({
        "calibration": serde_json::to_value(&calibration).unwrap_or(Value::Null),
        "pending": serde_json::to_value(&new_pending).unwrap_or(Value::Null),
    });
    let _ = update_schedule_state(state.inner(), |root| {
        set_path_value(root, &["automation_learning"], saved.clone());
    });
    let quiet = learn::in_quiet_hours(now, tz, 23, 7);
    Ok(json!({
        "tasks": tasks,
        "calibration": {
            "verified": calibration.verified, "hits": calibration.hits,
            "accuracy": calibration.accuracy(),
            "risk_mae": calibration.risk_mae,
            "duration_rel_err": calibration.duration_rel_err,
        },
        "quiet": { "active": quiet,
            "text": if quiet { "安静时段（23–7 点），学习建议静默展示不打扰" }
                else { "" } },
        "source": "backend",
    }))
}
