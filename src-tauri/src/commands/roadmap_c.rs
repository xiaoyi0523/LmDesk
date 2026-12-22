//! 路线图任务 C 命令层：SSH01-08 / FILE01-06 / DOCKER01-07。
//! 三个分发命令（action + payload JSON），业务在 lm-remote / lm-transfer / lm-docker，
//! 执行经已有 SSH 连接缓存与 Docker 客户端缓存，目标绑定当前所选连接。

use std::path::Path;

use crate::*;

use lm_remote::log_script as ls;
use lm_remote::server_admin as sa;

fn data_dir() -> PathBuf {
    store_path()
        .parent()
        .map(|p| p.join("roadmap-c"))
        .unwrap_or_else(|| crate::settings_backend::lmdesk_home().join("roadmap-c"))
}

fn str_of(payload: &serde_json::Value, key: &str) -> String {
    payload[key].as_str().unwrap_or("").to_string()
}

fn u64_of(payload: &serde_json::Value, key: &str, default: u64) -> u64 {
    payload[key].as_u64().unwrap_or(default)
}

fn bool_of(payload: &serde_json::Value, key: &str) -> bool {
    payload[key].as_bool().unwrap_or(false)
}

fn strings_of(payload: &serde_json::Value, key: &str) -> Vec<String> {
    payload[key]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn to_value<T: Serialize>(v: T) -> Result<serde_json::Value, String> {
    serde_json::to_value(v).map_err(friendly)
}

async fn ssh_run(
    state: &State<'_, AppState>,
    asset: &Asset,
    command: &str,
) -> Result<lm_ssh::ExecOutput, String> {
    let conn = ssh_conn(state, asset).await?;
    conn.exec_command(command).await.map_err(friendly)
}

/// 执行并要求退出码 0，失败保留 stderr 原因（SSH02 等操作后核对用）。
async fn ssh_run_ok(
    state: &State<'_, AppState>,
    asset: &Asset,
    command: &str,
    what: &str,
) -> Result<lm_ssh::ExecOutput, String> {
    let out = ssh_run(state, asset, command).await?;
    if out.exit_code != Some(0) {
        let reason = if out.stderr.trim().is_empty() {
            out.stdout.trim().to_string()
        } else {
            out.stderr.trim().to_string()
        };
        return Err(format!(
            "{what}失败（退出码 {:?}）: {reason}",
            out.exit_code
        ));
    }
    Ok(out)
}

// ---------- SSH01-08 ----------

#[tauri::command]
pub(crate) async fn ssh_admin(
    state: State<'_, AppState>,
    asset: Asset,
    action: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    match action.as_str() {
        // SSH01 概览汇总
        "overview" => {
            let out = ssh_run(&state, &asset, sa::OVERVIEW_COMMAND).await?;
            let probe = ssh_run(&state, &asset, sa::PLATFORM_PROBE_COMMAND).await?;
            let platform = sa::parse_platform(&probe.stdout);
            let mut value = to_value(sa::parse_overview(&out.stdout))?;
            value["platform"] = serde_json::json!(format!("{:?}", platform));
            value["platform_label"] = serde_json::json!(platform.label());
            Ok(value)
        }
        "platform" => {
            let probe = ssh_run(&state, &asset, sa::PLATFORM_PROBE_COMMAND).await?;
            let platform = sa::parse_platform(&probe.stdout);
            Ok(serde_json::json!({
                "platform": format!("{:?}", platform),
                "label": platform.label(),
            }))
        }
        // SSH01 SSH Config 导入预览（本地解析，不连远端）
        "ssh_config_preview" => {
            let existing = strings_of(&payload, "existing");
            to_value(sa::parse_ssh_config(&str_of(&payload, "text"), &existing))
        }
        // SSH02 systemd 列表 / 操作后重读 / 关联日志
        "systemd_list" | "service_list" => {
            let probe = ssh_run(&state, &asset, sa::PLATFORM_PROBE_COMMAND).await?;
            let platform = sa::parse_platform(&probe.stdout);
            let out = ssh_run(&state, &asset, sa::service_list_command(platform)).await?;
            if platform == sa::RemotePlatform::LinuxSystemd
                && (out.stdout.contains("systemctl: command not found")
                    || out.stdout.contains("System has not been booted with systemd"))
            {
                return Err("目标机未使用 systemd（systemctl 不可用），无法管理服务".into());
            }
            let units = sa::parse_service_list(platform, &out.stdout);
            Ok(serde_json::json!({
                "platform": format!("{:?}", platform),
                "platform_label": platform.label(),
                "units": units,
            }))
        }
        "systemd_action" | "service_action" => {
            let unit = str_of(&payload, "unit");
            let op = str_of(&payload, "op");
            let probe = ssh_run(&state, &asset, sa::PLATFORM_PROBE_COMMAND).await?;
            let platform = sa::parse_platform(&probe.stdout);
            let cmd = sa::service_action_command(platform, &unit, &op).map_err(friendly)?;
            ssh_run_ok(&state, &asset, &cmd, &format!("服务 {op} {unit}")).await?;
            let out = ssh_run(&state, &asset, sa::service_list_command(platform)).await?;
            let units = sa::parse_service_list(platform, &out.stdout);
            let current = units.iter().find(|u| u.name == unit).cloned();
            Ok(serde_json::json!({"ok": true, "unit": current, "units": units,
                "platform_label": platform.label()}))
        }
        "systemd_logs" => {
            let cmd = sa::systemd_logs_command(&str_of(&payload, "unit"), u64_of(&payload, "lines", 200) as u32)
                .map_err(friendly)?;
            let out = ssh_run(&state, &asset, &cmd).await?;
            Ok(serde_json::json!({"text": out.stdout, "stderr": out.stderr}))
        }
        // SSH03 Crontab 读取（时区 + 未来执行时间）/ 差异预览 / 防外部覆盖写入
        "cron_read" => {
            let out = ssh_run(&state, &asset, sa::CRON_READ_COMMAND).await?;
            Ok(cron_read_value(&out.stdout))
        }
        "cron_preview" => {
            let old = str_of(&payload, "old");
            let new = str_of(&payload, "new");
            let (removed, added) = sa::line_diff(&old, &new);
            let entries = sa::parse_crontab(&new);
            let server_now = parse_server_time(&str_of(&payload, "server_time"))
                .unwrap_or_else(|| chrono::Local::now().naive_local());
            let with_next: Vec<serde_json::Value> = entries
                .iter()
                .map(|e| {
                    let next = if e.valid && !e.is_env {
                        sa::cron_next_runs(&e.schedule, server_now, 3)
                            .map(|runs| {
                                runs.iter()
                                    .map(|r| r.format("%Y-%m-%d %H:%M").to_string())
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    serde_json::json!({"entry": e, "next_runs": next})
                })
                .collect();
            Ok(serde_json::json!({"removed": removed, "added": added, "entries": with_next}))
        }
        "cron_write" => {
            let cmd = sa::cron_write_command(&str_of(&payload, "old"), &str_of(&payload, "new"))
                .map_err(friendly)?;
            let out = ssh_run(&state, &asset, &cmd).await?;
            if out.exit_code == Some(9) {
                return Err("crontab 已被外部修改，已阻止覆盖，请刷新后重试".into());
            }
            if out.exit_code != Some(0) {
                return Err(format!(
                    "写入 crontab 失败（退出码 {:?}）: {}",
                    out.exit_code,
                    out.stderr.trim()
                ));
            }
            let read = ssh_run(&state, &asset, sa::CRON_READ_COMMAND).await?;
            Ok(cron_read_value(&read.stdout))
        }
        // SSH04 多文件日志追踪 / 断线续读
        "log_tail" => {
            let files = strings_of(&payload, "files");
            let cmd = ls::log_tail_command(&files, u64_of(&payload, "lines", 200) as u32)
                .map_err(friendly)?;
            // tail -F 会持续跟随：用 timeout 截取当前尾部快照，轮转标记仍可解析；
            // 实时续读由前端按 offset 调 log_resume 轮询（断线后标记缺失段）。
            let snapshot_cmd = format!("timeout 2 {cmd} || true");
            let out = ssh_run(&state, &asset, &snapshot_cmd).await?;
            let host = asset.host.clone().unwrap_or_else(|| asset.name.clone());
            let lines = ls::parse_log_tail(&host, &out.stdout, files.first().map(String::as_str).unwrap_or(""));
            let filtered = ls::filter_log_lines(
                &lines,
                &str_of(&payload, "keyword"),
                bool_of(&payload, "only_errors"),
                u64_of(&payload, "context", 0) as usize,
            );
            to_value(filtered)
        }
        "log_resume" => {
            let file = str_of(&payload, "file");
            let cmd = ls::log_resume_command(&file, u64_of(&payload, "offset", 0), u64_of(&payload, "lines", 200) as u32)
                .map_err(friendly)?;
            let out = ssh_run(&state, &asset, &cmd).await?;
            let host = asset.host.clone().unwrap_or_else(|| asset.name.clone());
            let lines = ls::parse_log_tail(&host, &out.stdout, &file);
            let end_size = out
                .stdout
                .lines()
                .find_map(|l| l.strip_prefix("LM_END_SIZE:"))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0);
            Ok(serde_json::json!({"lines": lines, "next_offset": end_size}))
        }
        // SSH05 tmux 持久会话
        "tmux_list" => {
            let out = ssh_run(&state, &asset, sa::TMUX_LIST_COMMAND).await?;
            to_value(sa::parse_tmux_sessions(&out.stdout).map_err(friendly)?)
        }
        "tmux_action" => {
            let op = str_of(&payload, "op");
            let cmd = sa::tmux_command(&op, &str_of(&payload, "name"), &str_of(&payload, "extra"))
                .map_err(friendly)?;
            if op == "attach" {
                // attach 需在交互终端执行，返回命令由前端发到终端
                return Ok(serde_json::json!({"terminal_command": cmd}));
            }
            ssh_run_ok(&state, &asset, &cmd, &format!("tmux {op}")).await?;
            let out = ssh_run(&state, &asset, sa::TMUX_LIST_COMMAND).await?;
            to_value(sa::parse_tmux_sessions(&out.stdout).map_err(friendly)?)
        }
        // SSH08 软件清单 / DNS / 连通性（注明由指定服务器发起）
        "software" => {
            let out = ssh_run(&state, &asset, sa::SOFTWARE_COMMAND).await?;
            to_value(sa::parse_software(&out.stdout))
        }
        "dns" => {
            let host = str_of(&payload, "host");
            let cmd = sa::dns_command(&host).map_err(friendly)?;
            let out = ssh_run(&state, &asset, &cmd).await?;
            Ok(serde_json::json!({
                "origin": "remote",
                "origin_label": format!("由服务器 {} 发起", asset.host.clone().unwrap_or_default()),
                "target": host,
                "ok": out.exit_code == Some(0) && !out.stdout.trim().is_empty(),
                "detail": out.stdout.trim(),
                "stderr": out.stderr.trim(),
            }))
        }
        "connectivity" => {
            let host = str_of(&payload, "host");
            let port = u64_of(&payload, "port", 0) as u16;
            let cmd = sa::connectivity_command(&host, port, u64_of(&payload, "timeout", 5) as u32)
                .map_err(friendly)?;
            let out = ssh_run(&state, &asset, &cmd).await?;
            let mut report = sa::parse_connectivity(&out.stdout, &format!("{host}:{port}"));
            if !out.stderr.trim().is_empty() && !report.ok {
                report.detail = format!("{}；{}", report.detail, out.stderr.trim());
            }
            let mut value = to_value(report)?;
            value["origin_label"] = serde_json::json!(format!(
                "由服务器 {} 发起",
                asset.host.clone().unwrap_or_default()
            ));
            Ok(value)
        }
        // SSH07 脚本库
        "script_list" => {
            let lib = ls::ScriptLibrary::load(&data_dir().join("scripts.json")).map_err(friendly)?;
            Ok(serde_json::json!({"scripts": lib.scripts, "categories": lib.categories()}))
        }
        "script_upsert" => {
            let entry: ls::ScriptEntry = serde_json::from_value(payload["entry"].clone())
                .map_err(|e| format!("脚本参数无效: {e}"))?;
            let path = data_dir().join("scripts.json");
            let mut lib = ls::ScriptLibrary::load(&path).map_err(friendly)?;
            let saved = lib.upsert(entry).map_err(friendly)?;
            lib.save(&path).map_err(friendly)?;
            to_value(saved)
        }
        "script_remove" => {
            let path = data_dir().join("scripts.json");
            let mut lib = ls::ScriptLibrary::load(&path).map_err(friendly)?;
            let removed = lib.remove(&str_of(&payload, "id"));
            lib.save(&path).map_err(friendly)?;
            Ok(serde_json::json!({"removed": removed}))
        }
        "script_preview" | "script_run" => script_preview_or_run(&state, &payload, action == "script_run").await,
        // SSH06 终端录制（本机落盘）
        "recording_list" => {
            to_value(ls::list_recordings(&data_dir().join("recordings")).map_err(friendly)?)
        }
        "recording_save" => {
            let mut recorder = ls::TerminalRecorder::new(
                &str_of(&payload, "title"),
                u64_of(&payload, "cols", 80) as u32,
                u64_of(&payload, "rows", 24) as u32,
                bool_of(&payload, "record_input"),
            );
            if let Some(events) = payload["events"].as_array() {
                for event in events {
                    let kind = event[1].as_str().unwrap_or("o");
                    let data = event[2].as_str().unwrap_or("");
                    if kind == "i" {
                        recorder.record_input(data);
                    } else {
                        recorder.record_output(data);
                    }
                }
            }
            let path = recorder
                .save(&data_dir().join("recordings"))
                .map_err(friendly)?;
            Ok(serde_json::json!({"path": path.to_string_lossy(), "events": recorder.event_count()}))
        }
        "recording_search" => {
            let path = recording_path(&str_of(&payload, "id"))?;
            let text = std::fs::read_to_string(&path).map_err(friendly)?;
            let hits = ls::search_recording(&text, &str_of(&payload, "keyword"));
            Ok(serde_json::json!({"hits": hits.iter().map(|(t, d)| serde_json::json!({"at_secs": t, "text": d})).collect::<Vec<_>>()}))
        }
        "recording_export" => {
            let src = recording_path(&str_of(&payload, "id"))?;
            let dest = str_of(&payload, "path");
            if dest.trim().is_empty() {
                return Err("导出路径不能为空".into());
            }
            let bytes = std::fs::copy(&src, &dest).map_err(friendly)?;
            Ok(serde_json::json!({"path": dest, "bytes": bytes}))
        }
        "recording_cleanup" => {
            let removed = ls::cleanup_recordings(
                &data_dir().join("recordings"),
                u64_of(&payload, "retention_days", 30) as u32,
            )
            .map_err(friendly)?;
            Ok(serde_json::json!({"removed": removed}))
        }
        other => Err(format!("未知 SSH 管理操作: {other}")),
    }
}

fn recording_path(id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err("录制文件 id 无效".into());
    }
    Ok(data_dir().join("recordings").join(id))
}

fn parse_server_time(text: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S").ok()
}

fn cron_read_value(stdout: &str) -> serde_json::Value {
    let mut timezone = String::new();
    let mut server_time = String::new();
    let mut cron_lines: Vec<String> = Vec::new();
    let mut section = "";
    for line in stdout.lines() {
        match line.trim() {
            "LM_TZ" => section = "tz",
            "LM_CRON" => section = "cron",
            _ => {
                if section == "tz" {
                    if timezone.is_empty() {
                        timezone = line.trim().to_string();
                    } else if server_time.is_empty() {
                        server_time = line.trim().to_string();
                    }
                } else if section == "cron" && !line.starts_with("LM_EXIT:") {
                    if !line.contains("no crontab for") {
                        cron_lines.push(line.to_string());
                    }
                }
            }
        }
    }
    let content = cron_lines.join("\n");
    let entries = sa::parse_crontab(&content);
    let server_now = parse_server_time(&server_time)
        .unwrap_or_else(|| chrono::Local::now().naive_local());
    let with_next: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let next = if e.valid && !e.is_env {
                sa::cron_next_runs(&e.schedule, server_now, 3)
                    .map(|runs| {
                        runs.iter()
                            .map(|r| r.format("%Y-%m-%d %H:%M").to_string())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            serde_json::json!({"entry": e, "next_runs": next})
        })
        .collect();
    serde_json::json!({
        "timezone": timezone,
        "server_time": server_time,
        "content": content,
        "entries": with_next,
    })
}

async fn script_preview_or_run(
    state: &State<'_, AppState>,
    payload: &serde_json::Value,
    run: bool,
) -> Result<serde_json::Value, String> {
    let lib = ls::ScriptLibrary::load(&data_dir().join("scripts.json")).map_err(friendly)?;
    let id = str_of(payload, "id");
    let entry = lib
        .scripts
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("脚本不存在: {id}"))?
        .clone();
    let values: std::collections::BTreeMap<String, String> =
        serde_json::from_value(payload["values"].clone()).unwrap_or_default();
    let targets: Vec<Asset> = serde_json::from_value(payload["targets"].clone())
        .map_err(|e| format!("目标主机参数无效: {e}"))?;
    if targets.is_empty() {
        return Err("未选择执行目标主机".into());
    }
    let labels: Vec<String> = targets
        .iter()
        .map(|a| format!("{}（{}）", a.name, a.host.clone().unwrap_or_default()))
        .collect();
    if !run {
        return ls::script_preview(&entry, &values, &labels).map_err(friendly);
    }
    let (rendered, warnings) = ls::render_script(&entry, &values).map_err(friendly)?;
    let batch_size = u64_of(payload, "batch_size", 1).max(1) as usize;
    let stop_on_failure = bool_of(payload, "stop_on_failure");
    let batches = ls::batch_plan(&labels, batch_size);
    let mut results: Vec<ls::BatchRunResult> = Vec::new();
    let mut offset = 0usize;
    for batch in &batches {
        if ls::should_stop_batch(&results, stop_on_failure) {
            for label in batch {
                results.push(ls::BatchRunResult {
                    host: label.clone(),
                    status: "skipped".into(),
                    stderr: "前一批次失败且已开启失败停止，未执行".into(),
                    ..Default::default()
                });
            }
            offset += batch.len();
            continue;
        }
        // 批内并发执行，逐主机回退出码
        let mut handles = Vec::new();
        for (i, label) in batch.iter().enumerate() {
            let target = targets[offset + i].clone();
            let label = label.clone();
            let rendered = rendered.clone();
            let state_clone = state.inner().clone();
            handles.push(tauri::async_runtime::spawn(async move {
                let conn = match ssh_conn_state(&state_clone, &target).await {
                    Ok(c) => c,
                    Err(e) => {
                        return ls::BatchRunResult {
                            host: label,
                            status: "failed".into(),
                            stderr: e,
                            ..Default::default()
                        }
                    }
                };
                match conn.exec_command(&rendered).await {
                    Ok(out) => ls::BatchRunResult {
                        host: label,
                        exit_code: out.exit_code.map(|c| c as i32),
                        stdout: out.stdout,
                        stderr: out.stderr,
                        status: if out.exit_code == Some(0) { "done" } else { "failed" }.into(),
                    },
                    Err(e) => ls::BatchRunResult {
                        host: label,
                        status: "failed".into(),
                        stderr: e.to_string(),
                        ..Default::default()
                    },
                }
            }));
        }
        for handle in handles {
            match handle.await {
                Ok(result) => results.push(result),
                Err(e) => results.push(ls::BatchRunResult {
                    status: "failed".into(),
                    stderr: format!("执行任务异常: {e}"),
                    ..Default::default()
                }),
            }
        }
        offset += batch.len();
    }
    Ok(serde_json::json!({"results": results, "warnings": warnings}))
}

// ---------- FILE01-06 ----------

#[tauri::command]
pub(crate) async fn file_roadmap(
    state: State<'_, AppState>,
    action: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    match action.as_str() {
        // FILE01/02/04 本地可续传拷贝（暂停/取消由前端任务状态区分：
        // 本命令同步执行到完成或校验失败；中断后清单保留，下次调用自动续传）
        "resumable_copy" => {
            let source = str_of(&payload, "source");
            let target = str_of(&payload, "target");
            let bandwidth = u64_of(&payload, "bandwidth_bps", 0);
            let outcome = tauri::async_runtime::spawn_blocking(move || {
                let mut limiter = lm_transfer::BandwidthLimiter::new(bandwidth);
                lm_transfer::copy_resumable(
                    Path::new(&source),
                    Path::new(&target),
                    Some(&mut limiter),
                    &|| false,
                    &|| false,
                    &mut |_, _| {},
                )
            })
            .await
            .map_err(friendly)?
            .map_err(friendly)?;
            match outcome {
                lm_transfer::CopyOutcome::Done { bytes, resumed_from, sha256 } => Ok(serde_json::json!({
                    "status": "done", "bytes": bytes, "resumed_from": resumed_from,
                    "sha256": sha256, "verify_note": "已校验大小与 SHA-256 后原子替换",
                })),
                lm_transfer::CopyOutcome::Paused { confirmed_offset } => Ok(serde_json::json!({
                    "status": "paused", "confirmed_offset": confirmed_offset,
                })),
                lm_transfer::CopyOutcome::Cancelled => Ok(serde_json::json!({"status": "cancelled"})),
            }
        }
        "resume_status" => {
            let target = PathBuf::from(str_of(&payload, "target"));
            let manifest = lm_transfer::ResumeManifest::load(&target);
            let part_len = std::fs::metadata(lm_transfer::part_path(&target))
                .map(|m| m.len())
                .unwrap_or(0);
            Ok(serde_json::json!({
                "has_manifest": manifest.is_some(),
                "manifest": manifest,
                "part_bytes": part_len,
            }))
        }
        "verify_file" => {
            let path = str_of(&payload, "path");
            let identity = lm_transfer::SourceIdentity {
                size: u64_of(&payload, "size", 0),
                mtime_secs: 0,
                sha256: str_of(&payload, "sha256"),
            };
            let actual_size = std::fs::metadata(&path).map_err(friendly)?.len();
            let actual_sha = if identity.sha256.is_empty() {
                String::new()
            } else {
                lm_transfer::sha256_file(Path::new(&path)).map_err(friendly)?
            };
            Ok(serde_json::json!({
                "ok": actual_size == identity.size
                    && (identity.sha256.is_empty() || actual_sha == identity.sha256),
                "actual_size": actual_size,
                "actual_sha256": actual_sha,
                "verify_note": lm_transfer::verify_scope_note(&identity),
            }))
        }
        // FILE03 目录对比与同步（本地-本地；远端清单由前端经 SFTP 递归列出后传入 target_entries）
        "sync_plan" => {
            let source_dir = str_of(&payload, "source_dir");
            let source = lm_transfer::scan_local_dir(Path::new(&source_dir), true).map_err(friendly)?;
            let target: Vec<lm_transfer::FileEntryInfo> =
                if let Some(entries) = payload.get("target_entries").filter(|v| v.is_array()) {
                    serde_json::from_value(entries.clone())
                        .map_err(|e| format!("目标清单参数无效: {e}"))?
                } else {
                    lm_transfer::scan_local_dir(Path::new(&str_of(&payload, "target_dir")), true)
                        .map_err(friendly)?
                };
            let plan = lm_transfer::build_sync_plan(
                &source,
                &target,
                &str_of(&payload, "mode"),
                bool_of(&payload, "first_sync"),
            )
            .map_err(friendly)?;
            to_value(plan)
        }
        "sync_execute_local" => {
            let source_dir = PathBuf::from(str_of(&payload, "source_dir"));
            let target_dir = PathBuf::from(str_of(&payload, "target_dir"));
            let plan: lm_transfer::SyncPlan = serde_json::from_value(payload["plan"].clone())
                .map_err(|e| format!("同步计划参数无效: {e}"))?;
            let outcome = tauri::async_runtime::spawn_blocking(move || {
                execute_local_sync(&source_dir, &target_dir, &plan)
            })
            .await
            .map_err(friendly)?;
            outcome
        }
        // FILE05 草稿 / 冲突 / 大日志分块搜索
        "draft_autosave" => {
            let path = data_dir().join("drafts.json");
            let mut store = lm_transfer::DraftStore::load(&path).map_err(friendly)?;
            let draft = store.autosave(
                &str_of(&payload, "key"),
                &str_of(&payload, "remote_path"),
                &str_of(&payload, "base_sha256"),
                &str_of(&payload, "content"),
            );
            store.save(&path).map_err(friendly)?;
            to_value(draft)
        }
        "draft_get" => {
            let store = lm_transfer::DraftStore::load(&data_dir().join("drafts.json")).map_err(friendly)?;
            to_value(store.get(&str_of(&payload, "key")).cloned())
        }
        "draft_restore" => {
            let path = data_dir().join("drafts.json");
            let mut store = lm_transfer::DraftStore::load(&path).map_err(friendly)?;
            let draft = store
                .restore_version(&str_of(&payload, "key"), u64_of(&payload, "index", 0) as usize)
                .map_err(friendly)?;
            store.save(&path).map_err(friendly)?;
            to_value(draft)
        }
        "draft_remove" => {
            let path = data_dir().join("drafts.json");
            let mut store = lm_transfer::DraftStore::load(&path).map_err(friendly)?;
            let removed = store.remove(&str_of(&payload, "key"));
            store.save(&path).map_err(friendly)?;
            Ok(serde_json::json!({"removed": removed}))
        }
        "remote_conflict" => Ok(serde_json::json!({
            "conflict": lm_transfer::remote_conflict(
                &str_of(&payload, "base_sha256"),
                &str_of(&payload, "current_sha256"),
            )
        })),
        "log_chunk" => {
            let chunk = lm_transfer::read_log_chunk(
                Path::new(&str_of(&payload, "path")),
                u64_of(&payload, "offset", 0),
                u64_of(&payload, "max_bytes", 256 * 1024) as usize,
            )
            .map_err(friendly)?;
            to_value(chunk)
        }
        "log_search" => {
            let hits = lm_transfer::search_in_file(
                Path::new(&str_of(&payload, "path")),
                &str_of(&payload, "keyword"),
                u64_of(&payload, "limit", 100) as usize,
            )
            .map_err(friendly)?;
            Ok(serde_json::json!({"offsets": hits}))
        }
        // FILE06 服务器间传输：计划 / 直传执行 / 本机中转执行
        "server_transfer_plan" => {
            let plan = lm_transfer::server_transfer_plan(
                &str_of(&payload, "source_label"),
                &str_of(&payload, "source_path"),
                &str_of(&payload, "target_label"),
                &str_of(&payload, "target_user"),
                &str_of(&payload, "target_host"),
                u64_of(&payload, "target_port", 22) as u16,
                &str_of(&payload, "target_path"),
                bool_of(&payload, "source_has_key_auth"),
                bool_of(&payload, "user_chose_relay"),
            )
            .map_err(friendly)?;
            to_value(plan)
        }
        "server_transfer_direct" => {
            let source_asset: Asset = serde_json::from_value(payload["source_asset"].clone())
                .map_err(|e| format!("源连接参数无效: {e}"))?;
            let plan = lm_transfer::server_transfer_plan(
                &source_asset.name,
                &str_of(&payload, "source_path"),
                &str_of(&payload, "target_label"),
                &str_of(&payload, "target_user"),
                &str_of(&payload, "target_host"),
                u64_of(&payload, "target_port", 22) as u16,
                &str_of(&payload, "target_path"),
                true,
                false,
            )
            .map_err(friendly)?;
            let out = ssh_run(&state, &source_asset, &plan.direct_command).await?;
            Ok(serde_json::json!({
                "mode": "direct",
                "ok": out.exit_code == Some(0),
                "exit_code": out.exit_code,
                "stderr": out.stderr,
                "note": plan.note,
            }))
        }
        "server_transfer_relay" => {
            let source_asset: Asset = serde_json::from_value(payload["source_asset"].clone())
                .map_err(|e| format!("源连接参数无效: {e}"))?;
            let target_asset: Asset = serde_json::from_value(payload["target_asset"].clone())
                .map_err(|e| format!("目标连接参数无效: {e}"))?;
            let source_path = str_of(&payload, "source_path");
            let target_path = str_of(&payload, "target_path");
            let temp = lm_transfer::relay_temp_path(&data_dir().join("relay"), &source_path);
            if let Some(parent) = temp.parent() {
                std::fs::create_dir_all(parent).map_err(friendly)?;
            }
            let source_conn = ssh_conn(&state, &source_asset).await?;
            let downloaded = source_conn
                .sftp_download(&source_path, &temp)
                .await
                .map_err(friendly)?;
            let sha256 = lm_transfer::sha256_file(&temp).map_err(friendly)?;
            let target_conn = ssh_conn(&state, &target_asset).await?;
            let uploaded = target_conn
                .sftp_upload(&temp, &target_path)
                .await
                .map_err(friendly);
            let _ = std::fs::remove_file(&temp);
            let uploaded = uploaded?;
            Ok(serde_json::json!({
                "mode": "relay",
                "ok": true,
                "bytes": uploaded,
                "downloaded": downloaded,
                "sha256": sha256,
                "source_path": source_path,
                "target_path": target_path,
                "note": "本机中转完成，临时文件已清理；哈希为中转文件 SHA-256",
            }))
        }
        other => Err(format!("未知文件操作: {other}")),
    }
}

fn execute_local_sync(
    source_dir: &Path,
    target_dir: &Path,
    plan: &lm_transfer::SyncPlan,
) -> Result<serde_json::Value, String> {
    use lm_transfer::SyncAction;
    let mut done: Vec<serde_json::Value> = Vec::new();
    let existing: Vec<String> = lm_transfer::scan_local_dir(target_dir, false)
        .map(|entries| entries.iter().map(|e| e.rel_path.clone()).collect())
        .unwrap_or_default();
    for item in &plan.items {
        let src = source_dir.join(&item.rel_path);
        let dst = target_dir.join(&item.rel_path);
        let result: Result<String, String> = (|| {
            match item.action {
                SyncAction::Skip => Ok("跳过（内容一致）".into()),
                SyncAction::Add | SyncAction::Overwrite => {
                    if item.action == SyncAction::Add && item.source_size.is_none() {
                        // 双向补回：目标 -> 源
                        copy_sync_file(&dst, &src)?;
                        return Ok("已补回源端".into());
                    }
                    copy_sync_file(&src, &dst)?;
                    Ok(if item.action == SyncAction::Add { "已新增" } else { "已覆盖" }.into())
                }
                SyncAction::Delete => {
                    if plan.first_sync_safe {
                        return Ok("首次同步保留，未删除".into());
                    }
                    std::fs::remove_file(&dst).map_err(friendly)?;
                    Ok("已删除".into())
                }
                SyncAction::Conflict => match item.choice.as_str() {
                    "overwrite" => {
                        copy_sync_file(&src, &dst)?;
                        Ok("冲突已按覆盖处理".into())
                    }
                    "rename" => {
                        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
                        let renamed = lm_transfer::conflict_rename(&item.rel_path, &existing, &date);
                        copy_sync_file(&src, &target_dir.join(&renamed))?;
                        Ok(format!("冲突已改名保留为 {renamed}"))
                    }
                    _ => Ok("冲突已跳过，保留双方".into()),
                },
            }
        })();
        done.push(serde_json::json!({
            "rel_path": item.rel_path,
            "ok": result.is_ok(),
            "detail": result.unwrap_or_else(|e| e),
        }));
    }
    Ok(serde_json::json!({"results": done}))
}

fn copy_sync_file(src: &Path, dst: &Path) -> Result<(), String> {
    lm_transfer::copy_resumable(src, dst, None, &|| false, &|| false, &mut |_, _| {})
        .map_err(friendly)?;
    Ok(())
}

// ---------- DOCKER01-07 ----------

#[tauri::command]
pub(crate) async fn docker_roadmap(
    state: State<'_, AppState>,
    asset: Asset,
    action: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // DOCKER01 绑定信息不连 daemon 也可生成（目标描述来自连接参数）
    if action == "compose_binding" {
        let compose_file = str_of(&payload, "compose_file");
        let content = lm_docker::read_compose_file(&compose_file).map_err(friendly)?;
        let (project, services) = lm_docker::parse_compose_project(&content);
        let params = docker_params(&asset);
        let binding = lm_docker::ComposeBinding {
            asset_id: asset.id.clone(),
            asset_name: asset.name.clone(),
            compose_file,
            project_name: if project.is_empty() {
                str_of(&payload, "project_name")
            } else {
                project
            },
            target_label: lm_docker::docker_target_label(&params),
        };
        return Ok(serde_json::json!({"binding": binding, "services": services}));
    }
    if action == "compose_check" {
        let binding: lm_docker::ComposeBinding =
            serde_json::from_value(payload["binding"].clone())
                .map_err(|e| format!("绑定参数无效: {e}"))?;
        lm_docker::check_compose_binding(&binding, &asset.id).map_err(friendly)?;
        return Ok(serde_json::json!({"ok": true, "target_label": binding.target_label}));
    }
    let client = docker_client(&state, &asset).await?;
    match action.as_str() {
        "container_snapshot" => {
            let inspect = client.inspect_container(&str_of(&payload, "id")).await.map_err(friendly)?;
            to_value(lm_docker::snapshot_from_inspect(&inspect))
        }
        "update_diff" => {
            let inspect = client.inspect_container(&str_of(&payload, "id")).await.map_err(friendly)?;
            let snapshot = lm_docker::snapshot_from_inspect(&inspect);
            let new_image = str_of(&payload, "new_image");
            let new_id = client.inspect_image_id(&new_image).await.unwrap_or_default();
            Ok(serde_json::json!({
                "snapshot": snapshot,
                "diff": lm_docker::container_update_diff(&snapshot, &new_image, &new_id),
                "note": "更新将保存旧配置、重建后健康检查，失败自动恢复；卷数据不删除但迁移后不可自动回滚",
            }))
        }
        "update_container" => client
            .update_container_recoverable(
                &str_of(&payload, "id"),
                &str_of(&payload, "new_image"),
                u64_of(&payload, "health_wait_secs", 30),
            )
            .await
            .map_err(friendly),
        "resources_apply" => {
            let limits: lm_docker::ResourceLimits =
                serde_json::from_value(payload["limits"].clone())
                    .map_err(|e| format!("资源限制参数无效: {e}"))?;
            client
                .update_resources(&str_of(&payload, "id"), &limits)
                .await
                .map_err(friendly)
        }
        "build_image" => {
            let auth: Option<lm_docker::RegistryAuth> =
                serde_json::from_value(payload["auth"].clone()).unwrap_or(None);
            client
                .build_image(
                    &str_of(&payload, "dockerfile"),
                    &str_of(&payload, "tag"),
                    &[],
                    auth.as_ref(),
                )
                .await
                .map_err(friendly)
        }
        "image_digest" => {
            let image = str_of(&payload, "image");
            let id = client.inspect_image_id(&image).await.map_err(friendly)?;
            Ok(serde_json::json!({"image": image, "image_id": id}))
        }
        "container_files" => client
            .container_files(&str_of(&payload, "id"), &str_of(&payload, "path"))
            .await
            .map_err(friendly),
        "container_download" => {
            let bytes = client
                .container_download(
                    &str_of(&payload, "id"),
                    &str_of(&payload, "path"),
                    &str_of(&payload, "local_tar"),
                )
                .await
                .map_err(friendly)?;
            Ok(serde_json::json!({"bytes": bytes}))
        }
        "container_upload" => {
            let bytes = client
                .container_upload(
                    &str_of(&payload, "id"),
                    &str_of(&payload, "local_file"),
                    &str_of(&payload, "container_dir"),
                )
                .await
                .map_err(friendly)?;
            Ok(serde_json::json!({"bytes": bytes}))
        }
        "multi_logs" => {
            let lines = client
                .multi_container_logs(
                    &strings_of(&payload, "ids"),
                    &str_of(&payload, "tail"),
                    &str_of(&payload, "keyword"),
                )
                .await
                .map_err(friendly)?;
            to_value(lines)
        }
        "cleanup_helpers" => client.cleanup_volume_helpers().await
            .map(|n| serde_json::json!(n)).map_err(friendly),
        "volume_backup" => client
            .volume_backup(
                &str_of(&payload, "volume"),
                &str_of(&payload, "local_tar"),
                &str_of(&payload, "helper_image"),
            )
            .await
            .map_err(friendly),
        "volume_restore" => client
            .volume_restore(
                &str_of(&payload, "local_tar"),
                &str_of(&payload, "new_volume"),
                &str_of(&payload, "helper_image"),
            )
            .await
            .map_err(friendly),
        "topology" => {
            let graph = client.topology().await.map_err(friendly)?;
            to_value(graph)
        }
        "topology_impact" => {
            let graph: lm_docker::TopologyGraph =
                serde_json::from_value(payload["graph"].clone())
                    .map_err(|e| format!("拓扑图参数无效: {e}"))?;
            Ok(serde_json::json!({
                "impact": lm_docker::topology_impact(&graph, &str_of(&payload, "node_id"))
            }))
        }
        other => Err(format!("未知 Docker 高级操作: {other}")),
    }
}
