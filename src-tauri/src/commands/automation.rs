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

/// R11 运行中心：最近/下一计划、错过、队列、等审批、待核对、失败、
/// 每运行每目标进度。运行记录走 SQL 分页下推（schedule_runs_page），
/// 每任务取最近一条也按 schedule_id 下推，低频任务不被高频挤掉；
/// targetProgress 按 run_id+target_id 展开，未采样如实 unsampled。
#[tauri::command]
pub(crate) fn automation_run_center(state: State<'_, AppState>,
    limit: Option<usize>, offset: Option<usize>) -> Result<Value, String> {
    let mut schedules = with_store(&state, |s| s.schedule_list().map_err(friendly))?;
    let limit = limit.unwrap_or(20).clamp(1, 100);
    let offset = offset.unwrap_or(0);
    // P12 每任务最近一条 + 总数：window 一次查询（轻量列+run_detail），
    // 替代逐任务 schedule_runs_page(1) 的 N 次查询与数组 find 匹配
    let latest = with_store(&state, |s| s.schedule_latest_runs().map_err(friendly))?;
    let latest_by_id: std::collections::HashMap<&str, &(lm_core::ScheduleRunLight, i64)> =
        latest.iter().map(|entry| (entry.0.schedule_id.as_str(), entry)).collect();
    for sch in &mut schedules {
        if let Some((run, _)) = latest_by_id.get(sch.id.as_str()) {
            let waiting = run.status == lm_core::TaskStatus::Paused
                && !run.run_detail.get("waiting_approval")
                    .map(|v| v.is_null()).unwrap_or(true);
            sch.last_status = if waiting { "awaiting_approval".into() }
                else { run.status.as_str().into() };
            if sch.last_run_at <= 0 { sch.last_run_at = run.started_at; }
        }
    }
    // 目标进度仍走 run_target_rows：只把每任务最近一条轻量记录
    // 适配成 TaskRecord（payload 只含 run_detail，无 log 宽字段）
    let latest_runs: Vec<lm_core::TaskRecord> = latest
        .iter()
        .map(|(run, _)| {
            let mut record = lm_core::TaskRecord::new("schedule", &run.title);
            record.id = run.id.clone();
            record.schedule_id = run.schedule_id.clone();
            record.source = "schedule".into();
            record.status = run.status;
            record.started_at = run.started_at;
            record.finished_at = run.finished_at;
            record.attempt = run.attempt.max(1);
            record.payload = json!({ "run_detail": run.run_detail });
            record
        })
        .collect();
    // 最近运行分页轻量版（总数真实，翻页不重不漏，不读 payload/log）
    let (recent_runs, runs_total) = with_store(&state, |s| {
        s.schedule_runs_page_light(limit, offset).map_err(friendly)
    })?;
    let now = now_secs();
    let pick = |t: &lm_core::Schedule| json!({
        "id": t.id, "name": t.name, "status": t.last_status,
        "last_run_at": t.last_run_at, "next_run_at": t.next_run_at,
        "enabled": t.enabled,
        "run_count": latest_by_id.get(t.id.as_str()).map(|(_, n)| *n).unwrap_or(0),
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
    // 每目标进度：最近运行逐目标行（run_id+target_id）+ 按 target_id 汇总
    let target_rows = lm_core::automation_run::run_target_rows(&latest_runs);
    let target_summary = lm_core::automation_run::summarize_run_targets(&target_rows);
    let unsampled = target_rows.iter().filter(|r| !r.sampled).count();
    Ok(json!({
        "recent": by_last.iter().take(8).map(|t| pick(t)).collect::<Vec<_>>(),
        "upcoming": by_next.iter().take(8).map(|t| pick(t)).collect::<Vec<_>>(),
        "missed": by_next.iter().filter(|t| t.next_run_at < now)
            .map(|t| pick(t)).collect::<Vec<_>>(),
        "queue": by_status(&["queued", "running"]),
        "awaitingApproval": by_status(&["awaiting_approval"]),
        "needsReconcile": by_status(&["unknown", "cancelled", "partial"]),
        "failed": by_status(&["failed", "partial", "timeout"]),
        "targetProgress": serde_json::to_value(&target_rows).unwrap_or_default(),
        "targetSummary": serde_json::to_value(&target_summary).unwrap_or_default(),
        "unsampledRuns": unsampled,
        "runsPage": {
            "total": runs_total, "limit": limit, "offset": offset,
            "runs": recent_runs.iter().map(|r| json!({
                "run_id": r.id, "schedule_id": r.schedule_id,
                "name": r.title, "status": r.status.as_str(),
                "started_at": r.started_at, "finished_at": r.finished_at,
                "attempt": r.attempt,
            })).collect::<Vec<_>>(),
        },
        "counts": { "total": schedules.len(),
            "enabled": schedules.iter().filter(|t| t.enabled).count(),
            "runs": latest.iter().map(|(_, n)| *n).sum::<i64>() },
    }))
}

/// Worker 状态文件路径（心跳记录，lib.rs 启动时写入并周期更新）。
pub(crate) fn worker_status_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("worker-status.json")
}
pub(crate) fn read_worker_status() -> Option<worker::WorkerStatus> {
    let body = std::fs::read_to_string(worker_status_path()).ok()?;
    serde_json::from_str(&body).ok()
}

/// R09 后台 Worker：明确两模式（托盘保活 vs 独立 worker），展示
/// worker ID/启动/最后心跳/库锁定状态与真实安装状态（真安装走
/// worker_install 命令，本命令只展示计划与状态）；install_verified
/// 只认真安装+心跳验证记录；不明文存主密码（结构上无此字段）。
#[tauri::command]
pub(crate) fn automation_worker_plan(state: State<'_, AppState>,
    platform: String) -> Value {
    let home = crate::settings_backend::lmdesk_home();
    let workdir = home.to_string_lossy().into_owned();
    let log_path = home.join("logs").join("worker.log")
        .to_string_lossy().into_owned();
    let cfg = worker::WorkerConfig {
        label: "com.lmdesk.worker".into(),
        // 与真安装同一路径口径；sidecar 缺失时计划里如实写
        // 期望落点，install.program_error 说明原因，不冒充 GUI exe。
        program: worker_program_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| std::env::current_exe()
                .map(|p| p.with_file_name(if cfg!(windows) {
                    "lm-worker.exe"
                } else {
                    "lm-worker"
                }).to_string_lossy().into_owned())
                .unwrap_or_else(|_| "lm-worker".into())),
        args: vec!["daemon".into(), "--data-dir".into(), workdir.clone()],
        workdir: workdir.clone(),
        log_path: log_path.clone(),
        schedule: worker::WorkerSchedule::Interval { secs: 60 },
        schedule_id: String::new(),
    };
    let all = [
        ("macos", "macOS LaunchAgent", worker::WorkerOs::MacOs),
        ("windows", "Windows Task Scheduler", worker::WorkerOs::Windows),
        ("linux", "Linux systemd user service", worker::WorkerOs::Linux),
    ];
    let install = worker_install_status_value();
    let install_os = install.get("os").and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    let install_verified = install.get("install_verified")
        .and_then(|v| v.as_bool()).unwrap_or(false);
    let installed = install.get("installed")
        .and_then(|v| v.as_bool()).unwrap_or(false);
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
                "workdir": workdir, "log_path": log_path,
                "installed": if *key == install_os {
                    json!(installed)
                } else { json!("unknown") },
                "install_verified": *key == install_os && install_verified,
                "cold_start_verified": false,
                "note": worker::SLEEP_DISCLAIMER,
                "error": plan.as_ref().err().cloned(),
            })
        }).collect();
    let now = now_secs();
    let status = read_worker_status();
    let store_locked = state.store.lock()
        .map(|guard| guard.is_none()).unwrap_or(true);
    let heartbeat_fresh = status.as_ref()
        .map(|st| st.heartbeat_fresh(now, 180)).unwrap_or(false);
    let unattended = status.as_ref()
        .map(|st| st.unattended_ready(now)).unwrap_or(false);
    json!({
        "plans": plans,
        "modes": [
            { "mode": "tray_keepalive",
              "label": worker::WorkerMode::TrayKeepalive.label(),
              "implementation": worker::WorkerMode::TrayKeepalive.implementation(),
              "available": true,
              "requires_unlocked_store": true,
              "note": "已解锁应用关窗留托盘可跑；退出整个应用即停，库锁定后调度等待解锁" },
            { "mode": "standalone_worker",
              "label": worker::WorkerMode::StandaloneWorker.label(),
              "implementation": worker::WorkerMode::StandaloneWorker.implementation(),
              "available": installed,
              "requires_unlocked_store": false,
              "install_verified": install_verified,
              "cold_start_verified": false,
              "unattended_ready": unattended,
              "note": if install_verified {
                  "已真安装并回读心跳验证；只跑已发布且已授权/无密钥任务，需凭证动作暂不执行，不明文存主密码"
              } else if installed {
                  "单元已安装但未验证心跳，请在无人值守 Worker 面板查看状态与日志"
              } else {
                  "尚未安装：在无人值守 Worker 面板点开启后真安装系统单元并启动"
              } },
        ],
        "status": {
            "worker_id": status.as_ref().map(|st| st.worker_id.clone()),
            "mode": status.as_ref().map(|st| serde_json::to_value(st.mode)
                .unwrap_or(Value::Null)),
            "pid": status.as_ref().map(|st| st.pid),
            "started_at": status.as_ref().map(|st| st.started_at),
            "last_heartbeat_at": status.as_ref().map(|st| st.last_heartbeat_at),
            "heartbeat_fresh": heartbeat_fresh,
            "store_locked": store_locked,
            "store_lock": if store_locked { "locked" } else { "unlocked" },
            "cold_start_verified": status.as_ref()
                .map(|st| st.cold_start_verified).unwrap_or(false),
            "install_verified": install_verified,
            "installed": installed,
            "install": install,
            "master_password_stored": false,
            "unattended_ready": unattended,
        },
        "current": if install_verified {
            "独立 Worker 已安装并验证心跳，桌面应用关闭后跑已授权任务；GUI 在线时已发布任务让位 Worker 调度"
        } else if installed {
            "独立 Worker 单元已安装但未验证心跳；托盘保活仍可跑"
        } else {
            "托盘保活：已解锁应用关窗常驻可跑；独立 Worker 尚未安装，可在无人值守 Worker 面板开启"
        },
        "sleepNote": worker::SLEEP_DISCLAIMER,
    })
}

/// R08 备份校验：按 backup ID 在备份目录解析实际清单与文件，
/// 流式验证长度+sha256 并调用 lm-core verify_manifest，证据由
/// 后端生成。用户填写的 exists/size/checksum/checksum_ok/drill_ok
/// 一律忽略；清单/文件缺失或旧清单无 sha256 为 unknown，不判通过。
/// keep 字段对齐：入参 keep_count（兼容旧 keep），出参同名。
#[tauri::command]
pub(crate) fn automation_backup_verify(input: Value) -> Value {
    use lm_core::automation_backup as backup;
    let backup_id = input.get("backup_id").and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    let dir_raw = input.get("dir").and_then(|v| v.as_str())
        .map(str::trim).filter(|v| !v.is_empty())
        .unwrap_or("~/lmdesk-backups");
    let dir = crate::settings_backend::expand_home(dir_raw);
    let keep_count = input.get("keep_count").and_then(|v| v.as_i64())
        .or_else(|| input.get("keep").and_then(|v| v.as_i64())).unwrap_or(0);
    let keep_days = input.get("keep_days").and_then(|v| v.as_i64()).unwrap_or(0);
    let drill_target = input.get("drill_target").and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    let prod_target = input.get("prod_target").and_then(|v| v.as_str())
        .unwrap_or("").trim().to_string();
    let retention_ok = keep_count > 0 || keep_days > 0;

    // backup ID 只作文件名成分，拒绝路径穿越
    let id_safe = !backup_id.is_empty()
        && backup_id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !backup_id.contains("..");
    let manifest = if id_safe {
        list_manifests(&dir.to_string_lossy()).into_iter()
            .find(|m| m.id == backup_id)
    } else { None };

    let (status, evidence, manifest_json, encrypted_state) = match &manifest {
        None => ("unknown".to_string(), Vec::new(), Value::Null, "unknown"),
        Some(m) if m.sha256.trim().is_empty() => {
            // 旧清单只有 fnv 校验和：流式核长度+fnv 作证据，
            // sha256 校验如实 unknown，不冒充已校验
            let path = dir.join(&m.file);
            let actual = backup::stream_file_digest(&path).ok();
            let ev = vec![json!({
                "path": m.file,
                "status": if actual.is_some() { "unknown" } else { "missing" },
                "expected_size": m.bytes,
                "actual_size": actual.as_ref().map(|d| d.size),
                "expected_sha256": Value::Null,
                "actual_sha256": actual.as_ref().map(|d| d.sha256.clone()),
                "error": "旧清单未记录 sha256，无法做哈希校验（新备份会自动记录）",
            })];
            ("unknown".to_string(), ev,
             serde_json::to_value(m).unwrap_or(Value::Null), "unencrypted")
        }
        Some(m) => {
            let core_manifest = backup::BackupManifest {
                id: m.id.clone(), created_at: m.created_at,
                source_target: m.asset_name.clone(),
                files: vec![backup::BackupFileEntry {
                    path: m.file.clone(), size: m.bytes,
                    sha256: m.sha256.clone(),
                }],
                total_bytes: m.bytes, encrypted: false,
                encryption_algo: None, verified: false,
            };
            let result = backup::verify_manifest_files(&core_manifest, &dir);
            (result.status.clone(),
             serde_json::to_value(&result.evidence)
                 .unwrap_or_default().as_array().cloned().unwrap_or_default(),
             serde_json::to_value(m).unwrap_or(Value::Null), "unencrypted")
        }
    };
    // 演练隔离：目标为空=unknown（不再默认 isolated=true）；
    // 等于生产/来源=failed；不同=仅隔离判定通过，未实际演练
    let source_name = manifest.as_ref().map(|m| m.asset_name.clone())
        .unwrap_or_default();
    let drill_state = if drill_target.is_empty() {
        "unknown"
    } else if drill_target == prod_target && !prod_target.is_empty()
        || drill_target == source_name && !source_name.is_empty() {
        "failed"
    } else if prod_target.is_empty() && source_name.is_empty() {
        "unknown"
    } else {
        "ok"
    };
    let file_state = match status.as_str() {
        "verified" => "ok", "failed" => "failed", _ => "unknown",
    };
    let checks = vec![
        json!({"key": "exists", "label": "备份清单与文件存在（按 backup ID 解析）",
            "state": if manifest.is_some() { file_state } else { "unknown" },
            "ok": manifest.is_some() && file_state == "ok"}),
        json!({"key": "checksum", "label": "流式校验长度与 sha256（后端证据）",
            "state": file_state, "ok": file_state == "ok"}),
        json!({"key": "encrypted", "label": "备份加密状态（业务库备份为明文 SQL）",
            "state": if encrypted_state == "unknown" { "unknown" } else { "warn" },
            "ok": false, "warn": encrypted_state != "unknown"}),
        json!({"key": "retention", "label": "保留策略已配置（keep_count/keep_days）",
            "state": if retention_ok { "ok" } else { "failed" },
            "ok": retention_ok}),
        json!({"key": "drill_isolation",
            "label": "恢复演练目标与生产隔离（仅判定，未实际演练）",
            "state": drill_state, "ok": drill_state == "ok"}),
    ];
    let ok = status == "verified" && retention_ok && drill_state != "failed";
    json!({
        "ok": ok,
        "status": if ok { "verified" } else { status.as_str() },
        "backup_id": backup_id,
        "dir": dir.to_string_lossy(),
        "manifest": manifest_json,
        "evidence": evidence,
        "checks": checks,
        "keep_count": keep_count, "keep_days": keep_days,
        "verified_at": now_secs(),
        "drill_executed": false,
        "note": "校验由后端按 backup ID 流式读实际文件生成证据；缺失为 unknown 不判通过。恢复演练未在此执行，只判定隔离，演练只许打隔离目标",
    })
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

/// 本地规则快速起草（R13：规则解析，不是语言模型）：自然语言→
/// 结构化草稿 + 影响预览。只起草，不授权不执行。模型起草见
/// automation_model_draft，两条路界面明确分开。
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
        "source": "rules", "mode": "rules",
        "note": "本地规则快速起草（关键词解析，非语言模型）：不自行授权、不直接执行，确认后才保存为自动化任务",
    })
}

/// 已知目标：前端真传优先，为空从连接库兜底（两条起草路共用）。
fn known_targets_or_store(state: &AppState,
    known_targets: Option<Vec<agent::KnownTarget>>) -> Vec<agent::KnownTarget> {
    let mut targets = known_targets.unwrap_or_default();
    if targets.is_empty() {
        if let Ok(assets) = with_store_state(state, |s| s.list(None).map_err(friendly)) {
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
    targets
}

/// R13 使用已配置模型起草：模型只生成 schema 草稿（JSON），后端
/// validate_model_draft 做能力校验（动作注册表/已知目标/危险强制
/// 审批/预授权剥离），再给影响预览；停用未授权，人工确认后才保存。
/// 无模型/请求失败/校验不过都保留草稿骨架返回，不丢弃不启用。
#[tauri::command]
pub(crate) async fn automation_model_draft(
    state: State<'_, AppState>,
    text: String,
    known_targets: Option<Vec<agent::KnownTarget>>,
    model_id: Option<String>,
) -> Result<Value, String> {
    let targets = known_targets_or_store(state.inner(), known_targets);
    let models = match with_store(&state, |s| ai_models_load(s)) {
        Ok(m) => m,
        Err(e) => return Ok(agent::preserved_failed_draft(&text,
            &format!("读取模型配置失败：{e}"))),
    };
    let config = match model_id.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(id) => models.iter().find(|m| m.id == id).cloned(),
        None => models.first().cloned(),
    };
    let Some(config) = config else {
        return Ok(agent::preserved_failed_draft(&text,
            "尚未配置 AI 模型，请先在 AI 设置里添加模型，或改用本地规则快速起草"));
    };
    let actions: Vec<Value> = registry::registry().iter()
        .filter(|a| a.supported)
        .map(|a| json!({"action": a.action, "name": a.name_zh,
            "targets": a.target_types, "needs_asset": a.needs_asset,
            "danger": a.danger >= 2,
            "params": a.params.iter().map(|p| p.name).collect::<Vec<_>>()}))
        .collect();
    let system = [
        "你是自动化任务起草器，只输出一个 JSON 对象，不要解释、不要代码围栏。",
        "结构：{\"name\":string,\"cron\":string|null,\"nodes\":[{\"id\":string,\"action\":string,\"target_asset_id\":string|null,\"config\":object,\"timeout_secs\":number,\"approval\":boolean}],\"edges\":[{\"from\":string,\"to\":string,\"condition\":\"success\"|\"failure\"|\"always\"}],\"missing\":[string],\"ambiguities\":[string]}。",
        "action 只能取可用动作表中的值；target_asset_id 只能取已知连接的 asset_id，不确定就填 null 并写入 missing，绝不编造连接；不确定的时间/参数写入 missing，不要猜。",
    ].join("")
        + &format!("可用动作：{}。已知连接：{}。",
            serde_json::to_string(&actions).unwrap_or_default(),
            serde_json::to_string(&targets.iter().map(|t| json!({
                "asset_id": t.asset_id, "name": t.name, "kind": t.kind}))
                .collect::<Vec<_>>()).unwrap_or_default());
    let messages = vec![
        ChatMessage::system(system),
        ChatMessage::user(text.clone()),
    ];
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let outcome = lm_ai::AiClient::new()
        .chat_stream(&config, &messages, cancel, |_| {}).await;
    let content = match outcome {
        Ok(out) => out.content,
        Err(e) => return Ok(agent::preserved_failed_draft(&text,
            &format!("模型请求失败：{e}"))),
    };
    let cleaned = content.trim()
        .trim_start_matches("```json").trim_start_matches("```")
        .trim_end_matches("```").trim();
    let raw: Value = match serde_json::from_str(cleaned) {
        Ok(v) => v,
        Err(e) => return Ok(agent::preserved_failed_draft(&text,
            &format!("模型输出不是合法 JSON 草稿：{e}"))),
    };
    let draft = match agent::validate_model_draft(&raw, &targets) {
        Ok(d) => d,
        Err(errors) => {
            let mut kept = agent::preserved_failed_draft(&text,
                &format!("模型草稿后端校验未通过：{}", errors.join("；")));
            kept["validation_errors"] = json!(errors);
            kept["raw_draft"] = raw;
            return Ok(kept);
        }
    };
    let nodes: Vec<Value> = draft.nodes.iter().map(|n| json!({
        "id": n.id, "action": n.action, "name": n.name,
        "target_type": n.target_type,
        "target_asset_id": n.target_asset_id,
        "config": n.config, "timeout_secs": n.timeout_secs,
        "approval": n.approval, "danger": n.danger,
    })).collect();
    let preview = automation_preview(json!({
        "nodes": nodes, "edges": draft.edges }));
    Ok(json!({
        "draft": {
            "name": if draft.name.is_empty() {
                text.chars().take(40).collect::<String>()
            } else { draft.name },
            "schedule": draft.cron.clone()
                .unwrap_or_else(|| "触发方式待确认".into()),
            "cron": draft.cron,
            "nodes": nodes, "edges": draft.edges,
            "enabled": false,
            "missing": draft.missing, "ambiguities": draft.ambiguities,
            "original_text": text,
        },
        "preview": preview,
        "missing": draft.missing, "ambiguities": draft.ambiguities,
        "authorized": false, "autoExecute": false,
        "source": "model", "mode": "model", "preserved": false,
        "model": config.model,
        "note": "使用已配置模型起草：模型只生成 schema 草稿，后端已做能力校验与影响预览，危险动作强制审批；停用未授权，人工确认后才保存",
    }))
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
    // P12 每任务最近 200 条：window 分组一次查询（轻量列，payload
    // 只抽 handling 标量），替代逐任务宽记录查询；单次遍历分组，
    // 后面按任务取样本不再 O(任务×记录) 全表 filter
    let runs = with_store(&state, |s| {
        s.schedule_runs_recent_grouped(200).map_err(friendly)
    })?;
    let mut runs_by_schedule: std::collections::HashMap<&str, Vec<&lm_core::ScheduleRunLight>> =
        std::collections::HashMap::new();
    for run in &runs {
        runs_by_schedule.entry(run.schedule_id.as_str()).or_default().push(run);
    }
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
        let actual = runs_by_schedule
            .get(pred.schedule_id.as_str())
            .map(|group| {
                group.iter()
                    .copied()
                    .filter(|r| r.started_at >= pred.next_run_at - 300
                        && r.finished_at > 0)
                    .min_by_key(|r| r.started_at)
            })
            .unwrap_or_default();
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
        let samples: Vec<learn::RunSample> = runs_by_schedule
            .get(sch.id.as_str())
            .map(|group| {
                group.iter()
                    .filter(|r| r.finished_at > 0)
                    .map(|r| learn::RunSample {
                        schedule_id: r.schedule_id.clone(), started_at: r.started_at,
                        duration_secs: (r.finished_at - r.started_at).max(0) as f64,
                        status: r.status.as_str().into(), target: r.target.clone(),
                        error_kind: classify(&r.error),
                        handling: r.handling.clone(),
                        handling_secs: r.handling_secs,
                    }).collect()
            })
            .unwrap_or_default();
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
