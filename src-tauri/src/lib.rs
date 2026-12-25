//! LmDesk Tauri 命令层：参数转换与转发，业务逻辑在各 lm-* crate。
//! 连接库需先 unlock_store（主密码）；数据库/SSH/Docker 命令以连接 JSON 为参数。

pub(crate) use std::collections::HashMap;
pub(crate) use std::path::PathBuf;
pub(crate) use std::sync::{Arc, Mutex};

pub(crate) use lm_ai::{ChatMessage, ModelConfig, PromptPreset, PublicModelConfig};
pub(crate) use lm_core::{Asset, AssetKind, AssetStore};
pub(crate) use lm_db::{ConnectionParams, DbDriver, QueryResult, TablePage, TreeNode};
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use tauri::{Emitter, Manager, State};

pub mod crash_log;
pub mod global_search;
pub mod scan;
pub mod settings_backend;

pub(crate) mod commands {
    pub(crate) mod state;
    pub(crate) mod app;
    pub(crate) mod db;
    pub(crate) mod db_advanced;
    pub(crate) mod ssh;
    pub(crate) mod docker;
    pub(crate) mod assets;
    pub(crate) mod remote;
    pub(crate) mod transfer;
    pub(crate) mod system;
    pub(crate) mod cli_ipc;
    pub(crate) mod ai;
    pub(crate) mod ai_tools;
    pub(crate) mod ai_tools_remote;
    pub(crate) mod ai_agent;
    pub(crate) mod mcp;
    pub(crate) mod ai_fusion;
    pub(crate) mod ai_fusion_collect;
    pub(crate) mod ai_fusion_parse;
    pub(crate) mod ai_fusion_plan;
    pub(crate) mod mcp_client;
    pub(crate) mod mcp_tools;
    pub(crate) mod monitor;
    pub(crate) mod disk;
    pub(crate) mod feed;
    pub(crate) mod roadmap_c;
    pub(crate) mod roadmap_d;
    pub(crate) mod safety_tasks;
    pub(crate) mod schedule;
    pub(crate) mod schedule_exec;
    pub(crate) mod schedule_gate;
    pub(crate) mod schedule_retry;
    pub(crate) mod schedule_url;
    pub(crate) mod automation;
    pub(crate) mod worker_unattended;
    pub(crate) mod worker_install;
    pub(crate) mod remote_ext;
    pub(crate) mod notify;
}
pub(crate) use commands::state::*;
pub(crate) use commands::app::*;
pub(crate) use commands::db::*;
pub(crate) use commands::db_advanced::*;
pub(crate) use commands::ssh::*;
pub(crate) use commands::docker::*;
pub(crate) use commands::assets::*;
pub(crate) use commands::remote::*;
pub(crate) use commands::transfer::*;
pub(crate) use commands::system::*;
pub(crate) use commands::cli_ipc::*;
pub(crate) use commands::ai::*;
pub(crate) use commands::ai_agent::*;
pub(crate) use commands::mcp::*;
pub(crate) use commands::mcp_client::*;
pub(crate) use commands::mcp_tools::*;
pub(crate) use commands::monitor::*;
pub(crate) use commands::disk::*;
pub(crate) use commands::feed::*;
pub(crate) use commands::roadmap_c::*;
pub(crate) use commands::roadmap_d::*;
pub(crate) use commands::safety_tasks::*;
pub(crate) use commands::schedule::*;
pub(crate) use commands::schedule_exec::*;
pub(crate) use commands::schedule_gate::*;
pub(crate) use commands::schedule_retry::*;
pub(crate) use commands::schedule_url::*;
pub(crate) use commands::automation::*;
pub(crate) use commands::worker_unattended::*;
pub(crate) use commands::worker_install::*;
pub(crate) use commands::remote_ext::*;
pub(crate) use commands::notify::*;

/// 托盘是否建成功。无托盘宿主的环境（如无 session bus 的 Linux）建托盘会失败，
/// 此时应用照常运行，关闭行为 tray 回退为每次询问，避免窗口隐藏后找不回来。
pub(crate) static TRAY_AVAILABLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 托盘跳转待消费目标（窗口销毁重建时前端挂载后取走）：
/// "incidents" | "approvals"。
pub(crate) static TRAY_PENDING_NAV: std::sync::Mutex<Option<&'static str>> =
    std::sync::Mutex::new(None);

/// 前端挂载后取走托盘跳转目标（取走即清）。
#[tauri::command]
fn tray_take_pending_nav() -> Option<String> {
    TRAY_PENDING_NAV.lock().ok()
        .and_then(|mut guard| guard.take().map(str::to_string))
}

/// 托盘摘要计数：(近24小时失败/未知运行, 等待审批运行)；
/// 连接库未解锁返回 None（菜单如实标注，不显示假 0）。
pub(crate) fn tray_summary_counts<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Option<(usize, usize)> {
    let state = app.try_state::<AppState>()?;
    let unlocked = state.store.lock().map(|g| g.is_some()).unwrap_or(false);
    if !unlocked {
        return None;
    }
    let now = chrono::Local::now().timestamp();
    let runs = all_schedule_runs(state.inner());
    let incidents = runs.iter().filter(|r| {
        matches!(r.status, lm_core::TaskStatus::Failed | lm_core::TaskStatus::Unknown)
            && r.finished_at >= now - 86400
    }).count();
    let approvals = runs.iter().filter(|r| {
        r.status == lm_core::TaskStatus::Paused
            && !r.payload.pointer("/run_detail/waiting_approval")
                .map(|v| v.is_null()).unwrap_or(true)
    }).count();
    Some((incidents, approvals))
}

pub(crate) fn tray_menu<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    lang: &str,
) -> tauri::Result<tauri::menu::Menu<R>> {
    let (open_label, quit_label) = settings_backend::tray_labels(lang);
    let (incident_label, approval_label, locked_label) =
        settings_backend::tray_summary_labels(lang);
    let (incidents, approvals) = match tray_summary_counts(app) {
        Some((i, a)) => (format!("{incident_label}：{i}"), format!("{approval_label}：{a}")),
        None => (format!("{incident_label}：{locked_label}"),
                 format!("{approval_label}：{locked_label}")),
    };
    let open_item =
        tauri::menu::MenuItem::with_id(app, "tray-open", open_label, true, None::<&str>)?;
    let incident_item = tauri::menu::MenuItem::with_id(
        app, "tray-incidents", incidents, true, None::<&str>)?;
    let approval_item = tauri::menu::MenuItem::with_id(
        app, "tray-approvals", approvals, true, None::<&str>)?;
    let quit_item = tauri::menu::MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;
    tauri::menu::Menu::with_items(app, &[&open_item, &incident_item, &approval_item, &quit_item])
}

/// 托盘摘要点击：打开主窗口并跳转（事件 + pending 双通道，
/// 窗口被销毁重建时前端挂载后取 pending，不丢跳转）。
pub(crate) fn tray_navigate<R: tauri::Runtime>(app: &tauri::AppHandle<R>, target: &'static str) {
    if let Ok(mut guard) = TRAY_PENDING_NAV.lock() {
        *guard = Some(target);
    }
    show_main_window(app);
    let _ = app.emit("tray-navigate", serde_json::json!({ "target": target }));
}

/// 语言切换时重建托盘菜单（审计四-25），即时生效。
pub(crate) fn rebuild_tray_menu(app: &tauri::AppHandle, lang: &str) -> Result<(), String> {
    if let Some(tray) = app.tray_by_id("lmdesk-tray") {
        let menu = tray_menu(app, lang).map_err(|e| e.to_string())?;
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let menu = tray_menu(app.handle(), &settings_backend::ui_language())?;
    // 托盘图标句柄由 Tauri 内部资源表持有，build 后无需自己保活
    let _tray = tauri::tray::TrayIconBuilder::with_id("lmdesk-tray")
        .icon(tauri::include_image!("icons/icon.png"))
        .tooltip("LmDesk")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-open" => show_main_window(app),
            "tray-incidents" => tray_navigate(app, "incidents"),
            "tray-approvals" => tray_navigate(app, "approvals"),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    // 摘要每 60 秒刷新（共享本地运行记录，不轮询远端主机、不调模型）
    let handle = app.handle().clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
        let lang = settings_backend::ui_language();
        if rebuild_tray_menu(&handle, &lang).is_err() {
            break;
        }
    });
    Ok(())
}

/// 独立 Worker 入口（系统调度拉起）：当前实现仍是隐藏 GUI 拉起
/// 同一进程（非最小 headless 二进制），连接库未解锁时调度等待，
/// 不明文存主密码；未真机验证前不宣称冷启动无人值守可用。
/// 睡眠/关机期间不承诺运行。
pub fn run_worker() {
    std::env::set_var("LMDESK_START_HIDDEN", "1");
    std::env::set_var("LMDESK_WORKER_MODE", "standalone_worker");
    run()
}

pub fn run() {
    // 数据目录解析失败（无 HOME/USERPROFILE）明确报错阻止启动，
    // 绝不以当前工作目录冒充数据目录（审计四-1）。
    if settings_backend::home_dir().is_none()
        && std::env::var_os("LMDESK_DATA_DIR").is_none()
    {
        eprintln!("[LmDesk] 无法解析用户主目录（HOME/USERPROFILE 均缺失），已阻止启动以免数据落入工作目录");
        return;
    }
    eprintln!(
        "[LmDesk] 数据目录：{}",
        settings_backend::lmdesk_home().display()
    );
    // CLI 鉴权令牌轮换（审计四-10）
    settings_backend::ensure_cli_token();
    // C06：默认启用即安装——启动后台确保 shim 就位（幂等，自检含执行 version，不阻塞启动）
    std::thread::spawn(|| {
        let r = settings_backend::ensure_installed();
        if !r.ok {
            eprintln!("[LmDesk] CLI 入口自动安装未完成：{}", r.error.unwrap_or_default());
        }
    });
    // 崩溃日志：panic + 原生信号捕获，脱敏落盘，不自动上传
    crash_log::install_panic_hook();
    crash_log::install_native_crash_handler();
    // 命令层 State 与后端巡检任务共用同一份 AppState（字段均为 Arc，Clone 即共享）。
    // 窗口隐藏到托盘只是 hide，进程不退出：隧道/MCP/巡检都随 AppState 常驻。
    let app_state = AppState::new();
    let patrol_state = app_state.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        // 自动更新：endpoint/pubkey 在 tauri.conf.json plugins.updater，
        // 指向 GitHub Releases latest.json，签名校验后才安装；
        // process 插件只开放 restart（更新装完重启，见 capabilities）。
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .manage(app_state)
        .setup(move |app| {
            // 托盘图标：菜单「打开主窗口 / 退出」，左键点击打开主窗口。
            // 注：Linux 默认托盘后端不派发左键点击事件（右键菜单可用，
            // 菜单里同样有「打开主窗口」）；Windows/macOS 左键直接打开。
            // 建托盘失败（无托盘宿主等）只警告不退出，关闭行为自动回退询问。
            // 系统通知点击回应用定位（须在首条通知发出前注册）
            register_notify_click(app.handle());
            match build_tray(app) {
                Ok(()) => TRAY_AVAILABLE.store(true, std::sync::atomic::Ordering::SeqCst),
                Err(e) => eprintln!("[LmDesk] 托盘图标创建失败，关闭窗口将改为每次询问：{e}"),
            }
            // 后端健康巡检：窗口隐藏/销毁后也继续跑（见 health_patrol_loop）
            tauri::async_runtime::spawn(health_patrol_loop(
                app.handle().clone(),
                patrol_state.clone(),
            ));
            // CLI 请求轮询（lmdesk list/open/claim/status）与自动备份调度：
            // 同样随进程常驻，窗口隐藏到托盘不影响。
            spawn_cli_request_poller(app.handle().clone(), patrol_state.clone());
            spawn_backup_scheduler(app.handle().clone(), patrol_state.clone());
            start_schedule_executor(app.handle().clone(), patrol_state.clone());
            // R09 Worker 状态心跳：记录 worker ID/模式/启动/心跳/库锁定，
            // 供运行中心如实展示；不写主密码，冷启动/安装验证恒 false
            // （真机实测前不宣称无人值守可用）。
            {
                let hb_state = patrol_state.clone();
                let worker_mode = std::env::var("LMDESK_WORKER_MODE")
                    .map(|v| v.trim() == "standalone_worker")
                    .unwrap_or(false);
                std::thread::spawn(move || {
                    let started_at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64).unwrap_or(0);
                    let worker_id = format!("{}-{}", std::process::id(), started_at);
                    loop {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64).unwrap_or(0);
                        let locked = hb_state.store.lock()
                            .map(|g| g.is_none()).unwrap_or(true);
                        let status = lm_core::automation_worker::WorkerStatus {
                            worker_id: worker_id.clone(),
                            mode: if worker_mode {
                                lm_core::automation_worker::WorkerMode::StandaloneWorker
                            } else {
                                lm_core::automation_worker::WorkerMode::TrayKeepalive
                            },
                            pid: std::process::id(),
                            started_at,
                            last_heartbeat_at: now,
                            store_lock: if locked {
                                lm_core::automation_worker::StoreLockState::Locked
                            } else {
                                lm_core::automation_worker::StoreLockState::Unlocked
                            },
                            cold_start_verified: false,
                            // 只认真安装+心跳验证过的记录（worker/install.json）
                            install_verified: worker_install_status_value()
                                .get("install_verified")
                                .and_then(|v| v.as_bool()).unwrap_or(false),
                            master_password_stored: false,
                        };
                        let path = worker_status_path();
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if let Ok(body) = serde_json::to_string(&status) {
                            let _ = std::fs::write(&path, body);
                        }
                        std::thread::sleep(std::time::Duration::from_secs(30));
                    }
                });
            }
            // LMDESK_START_HIDDEN=1：启动即隐藏到托盘（开机自启常驻用，
            // 也便于实测隐藏态内存）；窗口可能短暂闪现后隐藏。
            // 自动化验证钩子（无托盘宿主时测关窗销毁/重开流程用，正常使用不设）：
            // LMDESK_TEST_CLOSE_AFTER_SECS=N 启动 N 秒后关主窗口（走正常关闭行为），
            // LMDESK_TEST_REOPEN_AFTER_SECS=N 启动 N 秒后走托盘同款 show_main_window。
            for (var, reopen) in [
                ("LMDESK_TEST_CLOSE_AFTER_SECS", false),
                ("LMDESK_TEST_REOPEN_AFTER_SECS", true),
            ] {
                if let Ok(secs) = std::env::var(var) {
                    if let Ok(secs) = secs.trim().parse::<u64>() {
                        let handle = app.handle().clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(secs));
                            if reopen {
                                show_main_window(&handle);
                            } else if let Some(window) = handle.get_webview_window("main") {
                                let _ = window.close();
                            }
                        });
                    }
                }
            }
            if TRAY_AVAILABLE.load(std::sync::atomic::Ordering::SeqCst)
                && (std::env::args().any(|a| a == "--hidden")
                    || std::env::var("LMDESK_START_HIDDEN")
                        .map(|v| matches!(v.trim(), "1" | "true" | "yes"))
                        .unwrap_or(false))
            {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // 只拦截主窗口关闭；quit 放行、tray 隐藏常驻、destroy 放行真销毁
            // （进程靠 run loop 拦 ExitRequested 保活）、ask 通知前端弹对话框
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // ask 对话框选销毁窗口时的一次性放行
                if ALLOW_CLOSE_ONCE.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let tray_ok = TRAY_AVAILABLE.load(std::sync::atomic::Ordering::SeqCst);
                match read_close_behavior() {
                    "quit" => {}
                    // tray（默认）：隐藏到托盘常驻；托盘不可用时回退询问，防窗口找不回
                    "tray" if tray_ok => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    // destroy：不 prevent_close，窗口/WebView 真销毁释放内存，
                    // 进程与托盘/隧道/MCP/巡检继续跑，托盘打开时重建窗口。
                    // 托盘不可用时同样回退询问，防销毁后无处重开。
                    "destroy" if tray_ok => {}
                    // ask，及托盘不可用时的 tray/destroy
                    _ => {
                        api.prevent_close();
                        // payload=托盘是否可用：不可用时前端只给彻底退出，
                        // 避免选了隐藏/销毁后窗口找不回来
                        let _ = window.emit("close-behavior-ask", tray_ok);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info, get_close_behavior, set_close_behavior, app_show_window, tray_take_pending_nav, app_hide_to_tray, app_destroy_window, app_quit, store_status, store_reset, unlock_store, try_auto_unlock, remember_unlock_status, clear_remember_unlock, asset_list, asset_create, asset_update, asset_delete,
            setting_get, setting_set, asset_export, asset_import, db_test_connection, db_metadata, db_list_databases, db_list_tables, db_list_columns, db_table_page, db_execute, db_pool_status,
            redis_scan, redis_get, redis_set, redis_delete, redis_ttl,
            ssh_exec, ssh_metrics, ssh_sftp_list, ftp_list_entries, ssh_agent_identities,
            docker_containers, docker_images, docker_container_action, docker_container_logs, docker_rename_container,
            docker_networks, docker_volumes, docker_image_pull, docker_image_remove,
            serial_ports, ssh_terminal_open, ssh_terminal_write, ssh_terminal_resize, ssh_terminal_close, ssh_terminal_set_charset, terminal_log_append,
            telnet_exec, ftp_list, serial_send,
            local_terminal_open, local_terminal_write, local_terminal_resize, local_terminal_close, local_terminal_open_dir,
            asset_trash_list, asset_restore, asset_purge, asset_empty_trash,
            db_realtime_info, db_users, db_indexes,
            db_export_table, db_export_query, db_export_ddl, db_import_csv, db_import_sql, db_import_documents,
            docker_stats, docker_network_create, docker_network_remove, docker_volume_create, docker_volume_remove,
            docker_exec_open, docker_exec_write, docker_exec_resize, docker_exec_close,
            docker_container_commit, docker_image_tag, docker_image_push, docker_image_export, docker_image_import,
            docker_prune_images, docker_prune_volumes, docker_container_create_start, docker_volume_browse,
            compose_read, compose_write, compose_action, compose_cancel,
            redis_stream_range, redis_export, redis_import, redis_inspect_unknown, redis_set_json, redis_get_formatted, redis_set_formatted,
            mongo_collection_stats, mongo_get_validator, mongo_set_validator, mongo_query, mongo_aggregate, mongo_create_collection, mongo_drop_collection, mongo_rename_collection, es_create_index, es_delete_index, es_rename_index,
            recent_record, recent_list, recent_remove, recent_clear,
            local_list_dir, local_mkdir, local_remove, local_rename, local_copy, local_create_file, local_chmod, local_compress, local_decompress, remote_file_op, local_read_file, local_write_file, local_path_info, local_reveal,
            ftp_upload, ftp_download, ftp_upload_dir, ftp_download_dir, ftp_mkdir, ftp_rename, ftp_remove, sftp_upload, sftp_download, sftp_upload_dir, sftp_download_dir, sftp_mkdir, sftp_remove, sftp_rename, scp_upload, scp_download, transfer_cancel,
            app_data_dir, clear_cache, open_data_dir,
            driver_list, backup_now, cli_status, storage_stats,
            lock_password_set, lock_password_status, lock_password_verify,
            global_search::global_search, global_search::global_search_cancel,
            settings_backend::lock_config_get, settings_backend::lock_config_set, settings_backend::lock_password_clear,
            settings_backend::data_dir_status, settings_backend::data_dir_migrate, settings_backend::data_dir_decline_migration,
            settings_backend::lock_state_set, settings_backend::autostart_status, settings_backend::autostart_set,
            settings_backend::backup_status, settings_backend::install_id, settings_backend::tray_set_language,
            cli_apply, cli_claim_release, cli_force_release, cli_claims, cli_ack, cli_frontend_ready, open_external_url, backup_schedule_apply, check_update, update_install_channel, update_install_cancel,
            crash_log::crash_log_list, crash_log::crash_log_read, crash_log::crash_log_export, crash_log::crash_log_clear, crash_log::crash_log_report_frontend,
            db_schema, db_sync_compare_schema, db_sync_compare_data, db_sync_execute,
            db_table_design, db_design_preview, db_design_apply, db_design_types,
            tunnel_list, tunnel_create, tunnel_update, tunnel_delete, tunnel_start, tunnel_stop, tunnel_status,
            history_list, history_get, tag_list, tag_rename, tag_delete, empty_groups_get, empty_groups_set, group_rename, group_delete, history_page, history_export, history_delete_many, history_delete, history_clear, history_set_favorite, history_cleanup,
            asset_health_check, asset_health_check_all, asset_health_list,
            ai_models_list, ai_model_save, ai_model_delete, ai_model_test, ai_model_fetch_models,
            ai_presets_list, ai_preset_save, ai_preset_delete, ai_presets_reset,
            ai_chat_stream, ai_chat_cancel,
            ai_agent_stream, ai_tool_approve, ai_tools_list, ai_file_ledger_list, ai_file_revert, ai_file_redo, ai_always_rule_add, ai_always_rule_remove,
            ai_sessions_list, ai_session_create, ai_session_update, ai_session_delete,
            ai_messages_list, ai_message_append,
            ai_mcp_start, ai_mcp_stop, ai_mcp_status, ai_mcp_token_get, ai_mcp_token_reset,
            ai_mcp_config_save, ai_mcp_log_list, ai_mcp_log_clear, ai_mcp_sessions_clear, ai_mcp_self_test,
            ai_mcp_client_config_get, ai_mcp_client_config_save, ai_mcp_client_tools, ai_mcp_client_call,
            commands::ai_fusion::ai_fusion_overview, commands::ai_fusion::ai_fusion_run_create, commands::ai_fusion::ai_fusion_run_list, commands::ai_fusion::ai_fusion_run_get,
            commands::ai_fusion::ai_fusion_incident_list, commands::ai_fusion::ai_fusion_knowledge_search, commands::ai_fusion::ai_fusion_knowledge_add,
            commands::ai_fusion::ai_fusion_model_console, commands::ai_fusion::ai_fusion_diagnose, commands::ai_fusion::ai_fusion_plan_validate,
            commands::ai_fusion::ai_fusion_tools_list, commands::ai_fusion::ai_fusion_outbound_preview,
            commands::ai_fusion_plan::ai_fusion_plan_execute,
            local_service_scan,
            monitor_local_sample, monitor_processes, monitor_processes_page, monitor_process_tree, monitor_docker_containers, monitor_process_kill, monitor_process_priority, monitor_capabilities,
            monitor_remote_sample, monitor_remote_connections, monitor_remote_file_holders, monitor_remote_gpu, monitor_remote_smart,
            monitor_connections, monitor_overview, monitor_tray_metrics, monitor_tray_set_enabled,
            monitor_sampler_start, monitor_sampler_stop, monitor_sampler_status,
            monitor_history_config, monitor_history_query, monitor_history_at, monitor_history_events, monitor_recent_points, monitor_history_stats, monitor_history_prune,
            disk_scan_local, disk_scan_cancel, disk_scan_ssh, disk_index_children, disk_delete_local, disk_delete_ssh,
            feed_generate, feed_feedback, monitor_gpu, monitor_smart, monitor_smart_refresh, monitor_file_holders, monitor_history_prune_preview,
            roadmap_diag_collect, roadmap_diag_kill, roadmap_alert_evaluate, roadmap_alert_action, roadmap_alert_preview, roadmap_disk_forecast,
            roadmap_space_apply, roadmap_check_evaluate, roadmap_ai_sql_insight, roadmap_ai_health, roadmap_ai_plan, roadmap_ai_doc,
            audit_append, audit_list, audit_count, audit_verify, audit_export, audit_prune,
            guard_state_get, guard_state_set, redact_preview,
            snapshot_save, snapshot_list, snapshot_get, snapshot_delete, snapshot_usage,
            snapshot_restore_plan, snapshot_restore_execute,
            task_upsert, task_list, task_get, task_clear_finished, task_reconcile, task_action,
            schedule_upsert, schedule_list, schedule_delete, schedule_run_now, webhook_test,
            schedule_dry_run, schedule_runs, schedule_calendar, schedule_next_runs,
            schedule_templates, schedule_template_save, schedule_export, schedule_import,
            schedule_versions, schedule_rollback, schedule_trash_list, schedule_trash_restore,
            schedule_approve, schedule_heartbeat, schedule_trigger_event, schedule_health,
            schedule_replay, schedule_retry_failed, schedule_global_vars_get, schedule_global_vars_set,
            mail_notify_status, mail_notify_password_set, mail_notify_password_clear, mail_notify_test,
            automation_registry, automation_validate_dag, automation_preview,
            automation_run_center, automation_worker_plan, automation_backup_verify,
            automation_alert_eval, automation_agent_draft, automation_model_draft, automation_team_export,
            automation_learning,
            worker_status, worker_publish, worker_authorize, worker_revoke,
            worker_results, worker_check, worker_remote_plan,
            worker_install, worker_uninstall, worker_install_status,
            ssh_admin, file_roadmap, docker_roadmap,
            wb_query_start, wb_query_status, wb_query_stop, wb_query_abandon, wb_query_export_result,
            wb_tx_action, wb_tx_state, wb_session_close, wb_table_filter,
            wb_filter_presets_list, wb_filter_preset_save, wb_filter_preset_delete,
            wb_drafts_list, wb_draft_save, wb_draft_delete,
            wb_snippets_list, wb_snippet_save, wb_snippet_delete, wb_template_params,
            wb_explain, wb_explain_compare,
            wb_xlsx_preview, wb_xlsx_import, wb_xlsx_export, wb_dictionary_export,
            wb_migrate_plan, wb_migrate_execute,
            wb_testdata_preview, wb_testdata_apply, wb_testdata_cleanup,
            wb_batch_edit_preview, wb_batch_edit_apply,
            wb_backup_create, wb_backup_list, wb_backup_restore,
            wb_backup_plans_list, wb_backup_plan_save, wb_backup_plan_delete, wb_backup_run_due,
            wb_store_backup_preview, wb_store_restore,
            host_key_list, host_key_trust, host_key_revoke, host_key_import, host_key_export, host_key_probe,
            ssh_agent_identities_detailed, ssh_agent_test_sign,
            sftp_stat, sftp_chmod, sftp_chown, sftp_copy, compress_multi,
            transfer_pause, transfer_resume, transfer_set_rate, transfer_set_global_rate, transfer_cancel2,
            transfer_tasks, transfer_task_upsert, transfer_task_remove, transfer_tasks_clear_finished,
            telnet_open, telnet_write, telnet_resize, telnet_close,
            serial_open, serial_write, serial_set_signals, serial_signals, serial_close,
            docker_task_cancel, docker_long_task, docker_logs_stream, docker_cleanup_helpers,
            system_notify_send, system_notify_permission,
            redis_scan_mode, redis_ping, redis_key_meta, redis_collection_page, redis_get_bytes, redis_set_bytes, redis_export_progress, redis_big_keys_chunk,
            db_model_export, db_model_read, db_model_diff, db_model_version_save, db_model_versions,
            git_status, git_diff, git_commit, git_log, git_branches, git_checkout, git_push, git_pull, git_init,
            sql_files_scan, sql_files_apply
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app_handle, event| match event {
            // destroy 档关掉最后一个窗口时 Tauri 默认退出进程；托盘可用且
            // 关闭行为不是 quit 时拦下，进程/托盘/隧道/MCP/巡检继续常驻。
            // app.exit()（托盘「退出」/ask 选彻底退出）带 code，不拦。
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none()
                    && TRAY_AVAILABLE.load(std::sync::atomic::Ordering::SeqCst)
                    && read_close_behavior() != "quit"
                {
                    api.prevent_exit();
                }
            }
            // macOS 点 Dock 图标重开（窗口已销毁时重建，隐藏时显示）
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main_window(_app_handle),
            _ => {}
        });
}


#[cfg(test)]
mod tests;
