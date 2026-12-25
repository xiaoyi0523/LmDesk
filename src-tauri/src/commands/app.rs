//! 命令层分组：app（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

#[derive(Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub shell: String,
    /// 构建时注入的 git commit（build.rs 捕获）；空串=未注入，
    /// 前端如实显示，不拿版本号冒充。
    pub commit: String,
    /// CI 注入的构建时间（LMDESK_BUILD_TIME）；空串=未注入。
    pub build_time: String,
    /// debug / release
    pub profile: String,
    /// 目标三元组（编译期 TARGET）
    pub target: String,
}

#[tauri::command]
pub(crate) fn app_info() -> AppInfo {
    AppInfo {
        name: "LmDesk".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        shell: "Tauri 2".into(),
        commit: option_env!("LMDESK_GIT_COMMIT").unwrap_or_default().into(),
        build_time: option_env!("LMDESK_BUILD_TIME").unwrap_or_default().into(),
        profile: if cfg!(debug_assertions) { "debug" } else { "release" }.into(),
        target: option_env!("LMDESK_TARGET").unwrap_or_default().into(),
    }
}

/// 本机服务扫描：一键发现本机安装/运行的 MySQL/Docker/Redis 等服务。
/// 只扫 127.0.0.1，结果不上传；进度经 local-scan-progress 事件推送
/// （{stage, percent}）。连接库已解锁时标注已存在的连接防重复导入。
#[tauri::command]
pub(crate) async fn local_service_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<scan::LocalService>, String> {
    let progress: scan::ProgressFn = Box::new(move |stage: &str, percent: u8| {
        let _ = app.emit(
            "local-scan-progress",
            serde_json::json!({ "stage": stage, "percent": percent }),
        );
    });
    let mut results = scan::scan_local_services(Some(&progress)).await;
    // 已存在标注：同 kind + (同端口或 Docker 同 socket 路径)
    if let Ok(existing) = with_store(&state, |s| s.list(None).map_err(friendly)) {
        for svc in results.iter_mut() {
            if let Some(found) = existing.iter().find(|a| {
                a.kind.as_str() == svc.kind
                    && match svc.port {
                        Some(p) => a.port == Some(p),
                        None => a.host.as_deref() == Some(svc.host.as_str()),
                    }
            }) {
                svc.existing_asset_name = Some(found.name.clone());
            }
        }
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// 托盘常驻：关闭窗口行为四档 quit（彻底退出）/ tray（最小化到托盘，后端常驻）/
// destroy（销毁窗口，后端常驻，托盘打开时重建窗口）/ ask（每次询问），默认 tray。
// 持久化在 ~/.lmdesk/close-behavior 纯文本文件，
// 不进连接库——连接库未解锁（甚至还没建库）时关窗口也要能读到行为。
// ---------------------------------------------------------------------------

pub(crate) const CLOSE_BEHAVIOR_DEFAULT: &str = "tray";

pub(crate) fn close_behavior_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("close-behavior")
}

pub(crate) fn normalize_close_behavior(value: &str) -> Option<&'static str> {
    match value.trim() {
        "quit" => Some("quit"),
        "tray" => Some("tray"),
        "destroy" => Some("destroy"),
        "ask" => Some("ask"),
        _ => None,
    }
}

/// 读关闭行为：文件不存在/内容非法一律回默认 tray（不报错，关窗口路径不能被卡住）。
pub(crate) fn read_close_behavior() -> &'static str {
    std::fs::read_to_string(close_behavior_path())
        .ok()
        .and_then(|v| normalize_close_behavior(&v))
        .unwrap_or(CLOSE_BEHAVIOR_DEFAULT)
}

pub(crate) fn write_close_behavior(value: &str) -> Result<&'static str, String> {
    let value = normalize_close_behavior(value)
        .ok_or_else(|| format!("关闭窗口行为不合法：{value}（应为 quit / tray / destroy / ask）"))?;
    let path = close_behavior_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(friendly)?;
    }
    std::fs::write(&path, format!("{value}\n")).map_err(friendly)?;
    Ok(value)
}

#[tauri::command]
pub(crate) fn get_close_behavior() -> String {
    read_close_behavior().to_string()
}

#[tauri::command]
pub(crate) fn set_close_behavior(value: String) -> Result<String, String> {
    Ok(write_close_behavior(&value)?.to_string())
}

/// 显示并聚焦主窗口（托盘菜单/左键点击/命令共用）。
/// destroy 档关窗后窗口已不存在：按 tauri.conf.json 的主窗口配置重建并加载前端，
/// AppState（连接缓存/隧道/MCP/巡检）挂在 App 上不随窗口销毁，后端状态不丢；
/// 前端页面状态（页签/终端视图等）会重新加载，这是 destroy 档换内存的代价。
pub(crate) fn show_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .or_else(|| app.config().app.windows.first());
    match config {
        Some(config) => match tauri::WebviewWindowBuilder::from_config(app, config)
            .and_then(|builder| builder.build())
        {
            Ok(window) => {
                let _ = window.show();
                let _ = window.set_focus();
            }
            Err(e) => eprintln!("[LmDesk] 重建主窗口失败：{e}"),
        },
        None => eprintln!("[LmDesk] 配置里没有主窗口，无法重建"),
    }
}

/// ask 对话框选「销毁窗口」时前端调此命令关窗。此时关闭行为仍是 ask，
/// 直接 window.close() 会再次触发 CloseRequested 被拦截弹询问，故先置
/// 一次性放行标志，on_window_event 见标志直接放行并清掉。
pub(crate) static ALLOW_CLOSE_ONCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
pub(crate) fn app_show_window(app: tauri::AppHandle) {
    show_main_window(&app);
}

/// 隐藏主窗口到托盘：只 hide 不销毁 WebView，进程/隧道/MCP/巡检继续跑。
#[tauri::command]
pub(crate) fn app_hide_to_tray(window: tauri::Window) -> Result<(), String> {
    window.hide().map_err(friendly)
}

/// 销毁主窗口但进程常驻（ask 对话框选销毁窗口时走这里）。
/// 托盘不可用时销毁后无处重开，回退为隐藏，避免窗口找不回来。
#[tauri::command]
pub(crate) fn app_destroy_window(window: tauri::Window) -> Result<(), String> {
    if !TRAY_AVAILABLE.load(std::sync::atomic::Ordering::SeqCst) {
        return window.hide().map_err(friendly);
    }
    ALLOW_CLOSE_ONCE.store(true, std::sync::atomic::Ordering::SeqCst);
    window.close().map_err(friendly)
}

/// 彻底退出（托盘菜单「退出」/询问对话框选彻底退出时走这里，绕过关闭行为拦截）。
#[tauri::command]
pub(crate) fn app_quit(app: tauri::AppHandle) {
    app.exit(0);
}

#[derive(Serialize)]
pub struct StoreStatus {
    /// 本地已有加密连接库（含盐与校验器），需原主密码解锁；否则为首次创建。
    pub exists: bool,
}

/// 不解锁只看连接库是否已落盘，供解锁弹窗区分「首次创建 / 输入原密码」。
#[tauri::command]
pub(crate) fn store_status() -> StoreStatus {
    let path = store_path();
    let exists = path.is_file()
        && std::fs::metadata(&path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);
    StoreStatus { exists }
}

// ---------------------------------------------------------------------------
// 记住解锁：主密码存系统钥匙串（macOS 钥匙串 / Windows 凭据管理器 /
// Linux Secret Service），下次启动自动解锁，不再每次输密码。
// 只在用户勾选「记住解锁」后写入；取消勾选、重置连接库、钥匙串里的
// 密码已失效（换过主密码）时删除。钥匙串不可用（如 Linux 无 Secret
// Service）时如实返回警告，不假装已记住。
// ---------------------------------------------------------------------------

const KEYRING_SERVICE: &str = "app.lmdesk";
const KEYRING_USER: &str = "master-password";

fn keyring_entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("系统钥匙串不可用：{e}"))
}

fn remember_password_save(master_password: &str) -> Result<(), String> {
    keyring_entry()?
        .set_password(master_password)
        .map_err(|e| format!("主密码存入系统钥匙串失败：{e}"))
}

fn remember_password_load() -> Option<String> {
    keyring_entry().ok()?.get_password().ok()
}

fn remember_password_clear() {
    if let Ok(entry) = keyring_entry() {
        let _ = entry.delete_credential();
    }
}

/// 是否已记住解锁（钥匙串里有主密码），供设置页开关回显。
#[tauri::command]
pub(crate) fn remember_unlock_status() -> bool {
    remember_password_load().is_some()
}

/// 清除记住的解锁（设置页关掉开关时调用）。
#[tauri::command]
pub(crate) fn clear_remember_unlock() {
    remember_password_clear();
}

/// 忘记主密码时重置本地连接库（删 assets.db 及 WAL/SHM）；不可恢复。
#[tauri::command]
pub(crate) fn store_reset(state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut guard = state.store.lock().map_err(friendly)?;
        *guard = None;
    }
    // 库都删了，钥匙串里的旧主密码一并清掉，免得下次自动解锁新库失败
    remember_password_clear();
    clear_connection_caches(&state);
    let path = store_path();
    let path_str = path.display().to_string();
    for p in [
        path.clone(),
        PathBuf::from(format!("{path_str}-wal")),
        PathBuf::from(format!("{path_str}-shm")),
    ] {
        let _ = std::fs::remove_file(&p);
    }
    Ok(())
}

/// 解锁并返回可选警告：remember=true 把主密码存系统钥匙串（存失败返回
/// 警告文案，解锁本身已成功）；remember=false 清掉钥匙串里记住的密码。
#[tauri::command]
pub(crate) fn unlock_store(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    master_password: String,
    remember: Option<bool>,
) -> Result<Option<String>, String> {
    open_store(&app, &state, &master_password)?;
    Ok(match remember {
        Some(true) => remember_password_save(&master_password).err(),
        Some(false) => {
            remember_password_clear();
            None
        }
        None => None,
    })
}

/// 启动自动解锁：钥匙串里有记住的主密码就直接解锁，返回是否已解锁。
/// 没记住/钥匙串不可用返回 false（前端照常弹解锁框）；记住的密码已
/// 失效（换过主密码）时清掉它再返回 false，不反复拿错密码重试。
#[tauri::command]
pub(crate) fn try_auto_unlock(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    if state.store.lock().map_err(friendly)?.is_some() {
        return Ok(true);
    }
    let Some(master_password) = remember_password_load() else {
        return Ok(false);
    };
    match open_store(&app, &state, &master_password) {
        Ok(()) => Ok(true),
        Err(_) => {
            remember_password_clear();
            Ok(false)
        }
    }
}

fn open_store(
    app: &tauri::AppHandle,
    state: &State<'_, AppState>,
    master_password: &str,
) -> Result<(), String> {
    let path = store_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(friendly)?;
    }
    let store = AssetStore::open(&path, master_password).map_err(friendly)?;
    // 清理旧版 AI 设置明文残留（含旧 API Key 行），新版密钥加密存 secret setting
    let _ = store.setting_delete_prefix("setting:ai-model/");
    // 清理旧版锁屏密码明文残留（设置页曾把密码行打 setting: 键写入连接库）
    let _ = store.setting_delete("setting:general/锁屏设置/锁屏密码");
    *state.store.lock().map_err(friendly)? = Some(store);
    // 换库/换主密码后旧连接一律失效
    clear_connection_caches(&state);
    // MCP 开关持久化：上次启用过则解锁后按保存的端口/权限自动恢复启动
    // （token 加密存在连接库里，必须解锁后才能启动；已在运行则跳过）。
    let config = mcp_config_load_state(state.inner());
    let already_running = state
        .mcp
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false);
    if config.enabled && !already_running {
        let app_state = state.inner().clone();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let result = mcp_start_inner(
                app.clone(),
                &app_state,
                config.port,
                config.allow_sql,
                config.allow_terminal,
                config.asset_allowlist.clone(),
                config.ssh_mode.clone(),
                config.command_allowlist.clone(),
            )
            .await;
            let (ok, summary) = match &result {
                Ok(status) => (
                    true,
                    format!("解锁后自动恢复 MCP，端口 {}", status.config_port),
                ),
                Err(e) => (false, format!("解锁后自动恢复 MCP 失败：{e}")),
            };
            if !ok {
                use tauri::Emitter as _;
                let _ = app.emit("mcp-auto-start-failed", summary.clone());
            }
            if let Ok(guard) = app_state.store.lock() {
                if let Some(store) = guard.as_ref() {
                    let _ = mcp_log_append_store(
                        store,
                        McpCallLog::new("auto_start", None, None, None, summary, ok, 0, 0),
                    );
                }
            }
        });
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn asset_list(state: State<'_, AppState>, search: Option<String>) -> Result<Vec<Asset>, String> {
    with_store(&state, |s| s.list(search.as_deref()).map_err(friendly))
}

#[tauri::command]
pub(crate) fn asset_create(state: State<'_, AppState>, asset: Asset) -> Result<Asset, String> {
    with_store(&state, |s| s.create(asset).map_err(friendly))
}

#[tauri::command]
pub(crate) fn asset_update(state: State<'_, AppState>, asset: Asset) -> Result<Asset, String> {
    let (id, kind) = (asset.id.clone(), asset.kind);
    let updated = with_store(&state, |s| s.update(asset).map_err(friendly))?;
    evict_asset_caches(&state, &id, Some(kind));
    Ok(updated)
}

#[tauri::command]
pub(crate) fn asset_delete(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let deleted = with_store(&state, |s| s.delete(&id).map_err(friendly))?;
    if deleted {
        evict_asset_caches(&state, &id, None);
    }
    Ok(deleted)
}

#[tauri::command]
pub(crate) fn setting_get(state: State<'_, AppState>, key: String) -> Result<Option<String>, String> {
    with_store(&state, |s| s.setting_get(&key).map_err(friendly))
}

#[tauri::command]
pub(crate) fn setting_set(state: State<'_, AppState>, key: String, value: String) -> Result<(), String> {
    with_store(&state, |s| s.setting_set(&key, &value).map_err(friendly))
}
