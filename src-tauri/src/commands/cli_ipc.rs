//! CLI 协议/IPC 层（CLI 专项审计 C02/C03/C04 命令层/C10/C13/C14 后端强制）。
//!
//! 协议 v1：请求 JSON 字段 cmd/arg/asset_id?/lease_id?/request_id/ts/token/v=1；
//! 响应 {ok, request_id, status: delivered|pending|failed, data?, error?}。
//! open/send 发事件后等前端 cli_ack 最多 3 秒：ack ok=delivered、
//! 超时=ok+pending（未确认送达）、ack 失败=failed。send 语义为预填
//! （prefill，只填不回车），仅 ssh/本地终端资产。
//!
//! claim 注册表走本文件 `lease_adapter` 适配层：整合时把适配层函数体
//! 换成 settings_backend::cli 的 claim_lease/validate_lease/release_lease/
//! list_claims 即可，命令层其余代码不动。当前注册表仍是旧 pid 签名
//! （claim_acquire/claim_release/claim_holder），适配层先自带 lease 注册表
//! 实现契约语义（随机 lease_id + 过期回收），不依赖短命 CLI pid。

use crate::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex as StdMutex;

mod diagnose;
mod poller;
pub(crate) use poller::spawn_cli_request_poller;
#[cfg(test)]
mod tests;

pub(crate) const PROTOCOL_VERSION: u64 = 1;
const ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const FRONTEND_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

// ---------------------------------------------------------------------------
// claim lease 适配层（整合对接点：只改这一段）
// ---------------------------------------------------------------------------

/// 一条认领的对外视图。lease_id 是持有者凭证，不下发前端（cli_claims 剥掉）。
#[derive(Clone, Debug)]
pub(crate) struct LeaseInfo {
    pub(crate) asset_id: String,
    pub(crate) lease_id: String,
    pub(crate) label: String,
    pub(crate) since: i64,
    pub(crate) expires_at: i64,
}

/// lease 有效期（秒）。整合时以注册表实现为准，此处先定 30 分钟：
/// CLI 单次进程退出后靠过期回收，持有者可用同一 lease_id 续期（再 claim）。
const LEASE_TTL_SECS: i64 = 30 * 60;

static LEASES: StdMutex<Option<HashMap<String, LeaseInfo>>> = StdMutex::new(None);

fn now_secs() -> i64 {
    chrono::Local::now().timestamp()
}

/// 适配层内部：锁注册表并顺手回收过期 lease（过期即视为未认领）。
fn with_leases<T>(f: impl FnOnce(&mut HashMap<String, LeaseInfo>) -> T) -> T {
    let mut guard = LEASES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    let now = now_secs();
    map.retain(|_, l| l.expires_at > now);
    f(map)
}

/// 契约：claim_lease(asset_id, label) -> Result<lease_id, String>。
/// 适配层多回 expires_at（claim 响应要用）；整合后若注册表只回 lease_id，
/// 在此处用 list_claims 查 expires_at 补齐，调用方不变。
pub(crate) fn claim_lease(asset_id: &str, label: &str) -> Result<LeaseInfo, String> {
    with_leases(|map| {
        if let Some(existing) = map.get(asset_id) {
            return Err(format!(
                "该连接已被「{}」认领（{} 过期），请先 release 或等其过期",
                existing.label,
                chrono::DateTime::from_timestamp(existing.expires_at, 0)
                    .map(|t| t.format("%H:%M:%S").to_string())
                    .unwrap_or_default()
            ));
        }
        let now = now_secs();
        let info = LeaseInfo {
            asset_id: asset_id.to_string(),
            lease_id: uuid::Uuid::new_v4().to_string(),
            label: if label.trim().is_empty() { "CLI".into() } else { label.trim().into() },
            since: now,
            expires_at: now + LEASE_TTL_SECS,
        };
        map.insert(asset_id.to_string(), info.clone());
        Ok(info)
    })
}

/// 契约：validate_lease(asset_id, lease_id) -> bool（过期自动失效）。
pub(crate) fn validate_lease(asset_id: &str, lease_id: &str) -> bool {
    if lease_id.trim().is_empty() {
        return false;
    }
    with_leases(|map| map.get(asset_id).map(|l| l.lease_id == lease_id).unwrap_or(false))
}

/// 契约：release_lease(asset_id, Option<&lease_id>, force) -> bool。
/// force=true 时不校验 lease（GUI 强制释放/失败回滚）；否则必须匹配。
pub(crate) fn release_lease(asset_id: &str, lease_id: Option<&str>, force: bool) -> bool {
    with_leases(|map| match map.get(asset_id) {
        Some(l) if force || lease_id.map(|id| id == l.lease_id).unwrap_or(false) => {
            map.remove(asset_id);
            true
        }
        _ => false,
    })
}

/// 契约：list_claims() -> 当前全部未过期认领。
pub(crate) fn list_claims() -> Vec<LeaseInfo> {
    with_leases(|map| {
        let mut v: Vec<LeaseInfo> = map.values().cloned().collect();
        v.sort_by_key(|l| l.since);
        v
    })
}

/// 当前认领（未过期），无则 None。
pub(crate) fn current_lease(asset_id: &str) -> Option<LeaseInfo> {
    with_leases(|map| map.get(asset_id).cloned())
}

/// 持有者带原 lease 再次 claim 时续期，返回续期后的视图。
fn renew_lease(asset_id: &str, lease_id: &str) -> Option<LeaseInfo> {
    with_leases(|map| {
        let l = map.get_mut(asset_id)?;
        if l.lease_id != lease_id {
            return None;
        }
        l.expires_at = now_secs() + LEASE_TTL_SECS;
        Some(l.clone())
    })
}

// ---------------------------------------------------------------------------
// 前端就绪 + ACK（C10）
// ---------------------------------------------------------------------------

static FRONTEND_READY: AtomicBool = AtomicBool::new(false);

struct Ack {
    ok: bool,
    detail: Option<String>,
}

static PENDING_ACKS: StdMutex<Option<HashMap<String, std::sync::mpsc::Sender<Ack>>>> =
    StdMutex::new(None);

fn register_ack(request_id: &str) -> std::sync::mpsc::Receiver<Ack> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut guard = PENDING_ACKS.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(Default::default)
        .insert(request_id.to_string(), tx);
    rx
}

fn drop_ack(request_id: &str) {
    let mut guard = PENDING_ACKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = guard.as_mut() {
        map.remove(request_id);
    }
}

/// 前端监听注册完成后调用（app-lifecycle 挂好 cli-open/cli-send 后）。
#[tauri::command]
pub(crate) fn cli_frontend_ready() {
    FRONTEND_READY.store(true, Ordering::SeqCst);
}

/// 前端处理完一条 cli-open/cli-send 事件后回执，request_id 对应请求。
#[tauri::command]
pub(crate) fn cli_ack(request_id: String, ok: bool, detail: Option<String>) {
    FRONTEND_READY.store(true, Ordering::SeqCst);
    let tx = {
        let mut guard = PENDING_ACKS.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_mut().and_then(|map| map.remove(&request_id))
    };
    if let Some(tx) = tx {
        let _ = tx.send(Ack { ok, detail });
    }
}

pub(crate) fn frontend_ready() -> bool {
    FRONTEND_READY.load(Ordering::SeqCst)
}

/// 显示/重建主窗口并传播错误（C10：app.rs 的 show_main_window 吞错误，
/// CLI 路径走这里，失败可回滚 claim）。返回窗口此前是否已存在。
fn ensure_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<bool, String> {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        window.show().map_err(|e| format!("显示主窗口失败：{e}"))?;
        let _ = window.set_focus();
        return Ok(true);
    }
    // 新建窗口：前端监听尚未注册，先清就绪标志，等 cli_frontend_ready
    FRONTEND_READY.store(false, Ordering::SeqCst);
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .or_else(|| app.config().app.windows.first())
        .ok_or("配置里没有主窗口，无法重建")?;
    let window = tauri::WebviewWindowBuilder::from_config(app, config)
        .and_then(|builder| builder.build())
        .map_err(|e| format!("重建主窗口失败：{e}"))?;
    window.show().map_err(|e| format!("显示主窗口失败：{e}"))?;
    let _ = window.set_focus();
    Ok(false)
}

/// 新建窗口后等前端就绪（最长 5 秒轮询，替代旧固定 sleep 1200ms）。
/// 窗口原本存在时不等标志：事件后 ACK 本身就是送达证明，
/// 也避免旧前端没调 cli_frontend_ready 时每次 open 白等。
fn wait_frontend_ready(window_existed: bool) -> bool {
    if window_existed || frontend_ready() {
        return true;
    }
    let deadline = std::time::Instant::now() + FRONTEND_READY_TIMEOUT;
    while std::time::Instant::now() < deadline {
        if frontend_ready() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    frontend_ready()
}

/// 发事件并等 ACK：delivered / pending（超时未确认）/ Err（ack 失败或 emit 失败）。
enum Delivery {
    Delivered(Option<String>),
    Pending,
}

fn emit_and_wait_ack<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    event: &str,
    request_id: &str,
    payload: serde_json::Value,
) -> Result<Delivery, String> {
    let rx = register_ack(request_id);
    if let Err(e) = app.emit(event, payload) {
        drop_ack(request_id);
        return Err(format!("通知应用失败：{e}"));
    }
    match rx.recv_timeout(ACK_TIMEOUT) {
        Ok(ack) if ack.ok => Ok(Delivery::Delivered(ack.detail)),
        Ok(ack) => Err(ack
            .detail
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| "前端未能处理该请求".into())),
        Err(_) => {
            drop_ack(request_id);
            Ok(Delivery::Pending)
        }
    }
}

// ---------------------------------------------------------------------------
// C14 后端强制：终端写入口 claim 校验
// ---------------------------------------------------------------------------

/// session_id -> asset_id（ssh/local 终端 open 时登记，close/会话结束时注销）。
/// 写入口只拿到 session_id，靠这张表反查资产是否被认领。
static SESSION_ASSETS: StdMutex<Option<HashMap<String, String>>> = StdMutex::new(None);

pub(crate) fn register_terminal_session(session_id: &str, asset_id: &str) {
    if asset_id.is_empty() {
        return;
    }
    let mut guard = SESSION_ASSETS.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(Default::default)
        .insert(session_id.to_string(), asset_id.to_string());
}

pub(crate) fn unregister_terminal_session(session_id: &str) {
    let mut guard = SESSION_ASSETS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = guard.as_mut() {
        map.remove(session_id);
    }
}

/// CLI prefill 一次性放行票：预填最终经前端 ssh_terminal_write 写进 PTY，
/// 与 GUI 手工输入走同一入口，无法靠来源区分。send 发事件前登记
/// (asset_id, 文本原文与前端压缩换行后的形态)，写入口精确匹配才放行
/// 且只用一次；GUI 逐字输入/回车不匹配，仍被认领拦截。
struct PrefillAllowance {
    asset_id: String,
    texts: Vec<String>,
    expires_at: std::time::Instant,
}

static PREFILL_ALLOWANCES: StdMutex<Vec<PrefillAllowance>> = StdMutex::new(Vec::new());

fn grant_prefill_allowance(asset_id: &str, text: &str) {
    // 前端 prefillCmd 把连续换行压成空格并 trim（SshTerminal.vue）
    let normalized = text
        .split(|c| c == '\r' || c == '\n')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    let mut texts = vec![text.to_string()];
    if normalized != text {
        texts.push(normalized);
    }
    let mut guard = PREFILL_ALLOWANCES.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|a| a.expires_at > std::time::Instant::now());
    guard.push(PrefillAllowance {
        asset_id: asset_id.to_string(),
        texts,
        expires_at: std::time::Instant::now() + std::time::Duration::from_secs(15),
    });
}

fn consume_prefill_allowance(asset_id: &str, data: &str) -> bool {
    let mut guard = PREFILL_ALLOWANCES.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    guard.retain(|a| a.expires_at > now);
    if let Some(pos) = guard
        .iter()
        .position(|a| a.asset_id == asset_id && a.texts.iter().any(|t| t == data))
    {
        guard.remove(pos);
        true
    } else {
        false
    }
}

/// SSH/本地终端写入口校验：资产被 CLI 认领时 GUI 侧写入拒绝
/// （只读镜像的后端强制，不再只靠 CSS pointer-events）。
/// 未登记 session（内部调用等）不拦；CLI prefill 精确匹配放行票放行一次。
pub(crate) fn check_terminal_write(session_id: &str, data: &str) -> Result<(), String> {
    let asset_id = {
        let guard = SESSION_ASSETS.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().and_then(|map| map.get(session_id).cloned())
    };
    let Some(asset_id) = asset_id else {
        return Ok(());
    };
    let Some(lease) = current_lease(&asset_id) else {
        return Ok(());
    };
    if consume_prefill_allowance(&asset_id, data) {
        return Ok(());
    }
    Err(format!(
        "该连接已被 CLI 认领（{}），界面为只读镜像；释放认领后可输入",
        lease.label
    ))
}

// ---------------------------------------------------------------------------
// 协议请求/响应
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct CliRequest {
    pub(crate) cmd: String,
    pub(crate) arg: Option<String>,
    pub(crate) asset_id: Option<String>,
    pub(crate) lease_id: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) request_id: String,
    pub(crate) ts: i64,
    pub(crate) token: Option<String>,
}

fn resp_ok(request_id: &str, status: &str, data: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "status": status,
        "data": data,
    })
}

fn resp_err(request_id: &str, msg: impl Into<String>) -> serde_json::Value {
    serde_json::json!({
        "ok": false,
        "request_id": request_id,
        "status": "failed",
        "error": msg.into(),
    })
}

/// 目标解析（C02）：asset_id 精确优先且不回退名字；名字仅消歧，
/// 多义报错并列出候选 id，禁止模糊/第一个匹配 fallback。
pub(crate) fn resolve_asset<'a>(
    assets: &'a [Asset],
    asset_id: Option<&str>,
    name: Option<&str>,
) -> Result<&'a Asset, String> {
    if let Some(id) = asset_id.map(str::trim).filter(|s| !s.is_empty()) {
        return assets
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| format!("找不到 asset_id 为「{id}」的连接，先用 list 查看"));
    }
    let name = name.map(str::trim).filter(|s| !s.is_empty()).ok_or("缺少目标连接（asset_id 或连接名）")?;
    let matches: Vec<&Asset> = assets.iter().filter(|a| a.name == name).collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("找不到连接「{name}」，先用 list 查看连接名")),
        many => Err(format!(
            "有 {} 个连接同名「{name}」，请用 asset_id 指定：{}",
            many.len(),
            many.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join("、")
        )),
    }
}

/// send 预填只支持终端类资产（C03）：数据库等明确报错，不假装送达。
pub(crate) fn check_send_kind(asset: &Asset) -> Result<(), String> {
    match asset.kind {
        AssetKind::Ssh | AssetKind::LocalTerminal => Ok(()),
        kind => Err(format!(
            "连接「{}」是 {} 类型，send 预填只支持 SSH/本地终端连接",
            asset.name,
            kind.as_str()
        )),
    }
}

fn lease_gate(asset: &Asset, lease_id: Option<&str>, action: &str) -> Result<Option<LeaseInfo>, String> {
    let Some(lease) = current_lease(&asset.id) else {
        return Ok(None);
    };
    match lease_id {
        Some(id) if validate_lease(&asset.id, id) => Ok(Some(lease)),
        _ => Err(format!(
            "连接「{}」已被「{}」认领，{action} 必须带匹配的 lease_id（或在应用中强制释放）",
            asset.name, lease.label
        )),
    }
}

/// 处理一条已通过文件层校验（大小/ts/v/uuid/token）的 CLI 请求。
pub(crate) fn handle_cli_request<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CliRequest,
) -> serde_json::Value {
    let cfg = settings_backend::cli_config();
    let rid = req.request_id.as_str();
    let cmd = if req.cmd == "prefill" { "send" } else { req.cmd.as_str() };

    if cmd == "status" {
        let unlocked = state.store.lock().map(|g| g.is_some()).unwrap_or(false);
        return resp_ok(rid, "delivered", serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_VERSION,
            "enabled": cfg.enabled,
            "alias": cfg.alias,
            "locked": settings_backend::app_locked(),
            "unlocked": unlocked,
            "claim_enabled": cfg.claim,
            "frontend_ready": frontend_ready(),
            "message": format!(
                "LmDesk 运行中（版本 {}，CLI {}，别名 {}，连接库{}）",
                env!("CARGO_PKG_VERSION"),
                if cfg.enabled { "已启用" } else { "已禁用" },
                cfg.alias,
                if unlocked { "已解锁" } else { "未解锁" }
            ),
        }));
    }
    if !matches!(cmd, "list" | "open" | "claim" | "release" | "send" | "diagnose") {
        return resp_err(rid, format!("未知 CLI 请求：{cmd}"));
    }
    // diagnose 只读组装结构化计划：锁定/CLI 禁用时仍拒绝（要读连接库），
    // 但不要求前端就绪、不发事件、不执行任何动作。
    if cmd == "diagnose" {
        if settings_backend::app_locked() {
            return resp_err(rid, "LmDesk 已锁定，CLI 操作暂停；请先在应用中解锁");
        }
        if !cfg.enabled {
            return resp_err(rid, "CLI 已在 LmDesk 设置中禁用，请先在设置里启用 CLI");
        }
        return match diagnose::diagnose_data(state, req.asset_id.as_deref(), req.arg.as_deref()) {
            Ok(data) => resp_ok(rid, "delivered", data),
            Err(e) => resp_err(rid, e),
        };
    }

    // release 是清理动作：claim 功能关闭、CLI 禁用、应用锁定都不挡（C04），
    // 带 asset_id 时甚至不需要连接库解锁即可释放。
    if cmd == "release" {
        return handle_release(app, state, req);
    }

    if settings_backend::app_locked() {
        return resp_err(rid, "LmDesk 已锁定，CLI 操作暂停；请先在应用中解锁");
    }
    if !cfg.enabled {
        return resp_err(rid, "CLI 已在 LmDesk 设置中禁用，请先在设置里启用 CLI");
    }
    if cmd == "claim" && !cfg.claim {
        return resp_err(rid, "CLI 认领未在 LmDesk 设置中允许，请先开启「允许 CLI 认领连接」");
    }

    let assets = match with_store_state(state, |s| s.list(None).map_err(friendly)) {
        Ok(a) => a,
        Err(e) => return resp_err(rid, e),
    };

    if cmd == "list" {
        let items: Vec<serde_json::Value> = assets
            .iter()
            .map(|a| {
                let lease = current_lease(&a.id);
                serde_json::json!({
                    "id": a.id,
                    "name": a.name,
                    "kind": a.kind.as_str(),
                    "type": a.kind.as_str(),
                    "host": a.host.clone().unwrap_or_default(),
                    "claimed": lease.is_some(),
                    "holder_label": lease.as_ref().map(|l| l.label.clone()),
                    "claim_expires_at": lease.as_ref().map(|l| l.expires_at),
                })
            })
            .collect();
        return resp_ok(rid, "delivered", serde_json::json!({ "items": items }));
    }

    // send 的 arg：带 asset_id 时 arg 即预填文本；否则「连接名\n文本」
    let (name_arg, send_text): (Option<&str>, Option<String>) = if cmd == "send" {
        if req.asset_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_some() {
            (None, req.arg.clone())
        } else {
            match req.arg.as_deref().and_then(|a| a.split_once('\n')) {
                Some((name, text)) => (Some(name), Some(text.to_string())),
                None => (req.arg.as_deref(), None),
            }
        }
    } else {
        (req.arg.as_deref(), None)
    };

    let asset = match resolve_asset(&assets, req.asset_id.as_deref(), name_arg) {
        Ok(a) => a.clone(),
        Err(e) => return resp_err(rid, e),
    };

    match cmd {
        "send" => handle_send(app, req, &asset, send_text),
        "claim" => handle_claim(app, req, &asset),
        "open" => {
            // claim 功能已关闭时旧认领不挡 open，顺手回收（C04）
            if !cfg.claim {
                if release_lease(&asset.id, None, true) {
                    let _ = app.emit("cli-release", serde_json::json!({
                        "asset_id": asset.id, "id": asset.id, "name": asset.name,
                    }));
                }
            } else if let Err(e) = lease_gate(&asset, req.lease_id.as_deref(), "open") {
                return resp_err(rid, e);
            }
            let lease = current_lease(&asset.id);
            open_and_wait(app, req, &asset, false, lease.as_ref())
        }
        _ => unreachable!(),
    }
}

fn handle_release<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CliRequest,
) -> serde_json::Value {
    let rid = req.request_id.as_str();
    // asset_id 精确释放，不查连接库（锁定/未解锁也能清理认领）
    let (asset_id, asset_name) =
        if let Some(id) = req.asset_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            (id.to_string(), None)
        } else {
            let assets = match with_store_state(state, |s| s.list(None).map_err(friendly)) {
                Ok(a) => a,
                Err(e) => return resp_err(rid, format!("{e}；或改用 asset_id 释放")),
            };
            match resolve_asset(&assets, None, req.arg.as_deref()) {
                Ok(a) => (a.id.clone(), Some(a.name.clone())),
                Err(e) => return resp_err(rid, e),
            }
        };
    let Some(lease) = current_lease(&asset_id) else {
        return resp_err(rid, "该连接未被认领（或认领已过期）");
    };
    if !validate_lease(&asset_id, req.lease_id.as_deref().unwrap_or("")) {
        return resp_err(
            rid,
            format!(
                "连接已被「{}」认领，release 必须带匹配的 lease_id（或在应用中强制释放）",
                lease.label
            ),
        );
    }
    release_lease(&asset_id, req.lease_id.as_deref(), false);
    let _ = app.emit("cli-release", serde_json::json!({
        "request_id": rid, "asset_id": asset_id, "id": asset_id, "name": asset_name,
    }));
    resp_ok(rid, "delivered", serde_json::json!({
        "asset_id": asset_id,
        "message": "已释放认领，应用恢复控制",
    }))
}

fn handle_send<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CliRequest,
    asset: &Asset,
    send_text: Option<String>,
) -> serde_json::Value {
    let rid = req.request_id.as_str();
    if let Err(e) = check_send_kind(asset) {
        return resp_err(rid, e);
    }
    let text = send_text.unwrap_or_default();
    if text.trim().is_empty() {
        return resp_err(rid, "用法：send <连接> <要预填的文本>（只预填不回车）");
    }
    let lease = match lease_gate(asset, req.lease_id.as_deref(), "send") {
        Ok(l) => l,
        Err(e) => return resp_err(rid, e),
    };
    // 无窗口时主动建窗（C10），建窗/显示失败明确报错不假装送达
    let window_existed = match ensure_main_window(app) {
        Ok(w) => w,
        Err(e) => return resp_err(rid, e),
    };
    if !wait_frontend_ready(window_existed) {
        return resp_ok(rid, "pending", serde_json::json!({
            "asset_id": asset.id,
            "message": format!("应用前端未就绪，预填未确认送达：连接「{}」", asset.name),
        }));
    }
    grant_prefill_allowance(&asset.id, &text);
    let payload = serde_json::json!({
        "request_id": rid,
        "asset_id": asset.id,
        "id": asset.id,
        "name": asset.name,
        "kind": asset.kind.as_str(),
        "text": text,
        "mode": "prefill",
        "lease_id": req.lease_id,
        "holder_label": lease.as_ref().map(|l| l.label.clone()),
    });
    match emit_and_wait_ack(app, "cli-send", rid, payload) {
        Ok(Delivery::Delivered(detail)) => resp_ok(rid, "delivered", serde_json::json!({
            "asset_id": asset.id,
            "message": detail.filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| format!("已向连接「{}」预填输入（未回车，核对后回车执行）", asset.name)),
        })),
        Ok(Delivery::Pending) => resp_ok(rid, "pending", serde_json::json!({
            "asset_id": asset.id,
            "message": format!("预填请求已发出但未确认送达：连接「{}」，请在应用中核对", asset.name),
        })),
        Err(e) => resp_err(rid, format!("预填失败：{e}")),
    }
}

fn handle_claim<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CliRequest,
    asset: &Asset,
) -> serde_json::Value {
    let rid = req.request_id.as_str();
    let label = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("CLI");
    // 带原 lease 再次 claim = 续期；否则新建，冲突报错
    let lease = match req.lease_id.as_deref().and_then(|id| renew_lease(&asset.id, id)) {
        Some(l) => l,
        None => match claim_lease(&asset.id, label) {
            Ok(l) => l,
            Err(e) => return resp_err(rid, e),
        },
    };
    let mut resp = open_and_wait(app, req, asset, true, Some(&lease));
    // 窗口/前端明确失败时回滚认领，不留无人知晓的占用（C10）；
    // pending（未确认）保留 lease，响应里带 lease_id 供 release/续期。
    if resp.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        release_lease(&asset.id, Some(&lease.lease_id), true);
        return resp;
    }
    if let Some(data) = resp.get_mut("data").and_then(|d| d.as_object_mut()) {
        data.insert("lease_id".into(), serde_json::json!(lease.lease_id));
        data.insert("expires_at".into(), serde_json::json!(lease.expires_at));
        data.insert("holder_label".into(), serde_json::json!(lease.label));
    }
    resp
}

/// open/claim 共用：建窗 -> 等就绪 -> 发 cli-open -> 等 ACK。
fn open_and_wait<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CliRequest,
    asset: &Asset,
    claim: bool,
    lease: Option<&LeaseInfo>,
) -> serde_json::Value {
    let rid = req.request_id.as_str();
    let window_existed = match ensure_main_window(app) {
        Ok(w) => w,
        Err(e) => return resp_err(rid, e),
    };
    if !wait_frontend_ready(window_existed) {
        return resp_ok(rid, "pending", serde_json::json!({
            "asset_id": asset.id,
            "message": format!(
                "应用前端未就绪，{}未确认送达：连接「{}」，请在应用中核对",
                if claim { "认领已登记但打开" } else { "打开" },
                asset.name
            ),
        }));
    }
    let payload = serde_json::json!({
        "request_id": rid,
        "asset_id": asset.id,
        "id": asset.id,
        "name": asset.name,
        "kind": asset.kind.as_str(),
        "claim": claim,
        "lease_id": lease.map(|l| l.lease_id.clone()),
        "holder_label": lease.map(|l| l.label.clone()),
    });
    match emit_and_wait_ack(app, "cli-open", rid, payload) {
        Ok(Delivery::Delivered(detail)) => resp_ok(rid, "delivered", serde_json::json!({
            "asset_id": asset.id,
            "message": detail.filter(|d| !d.trim().is_empty()).unwrap_or_else(|| {
                if claim {
                    format!("已认领连接「{}」，已在 LmDesk 中打开", asset.name)
                } else {
                    format!("已在 LmDesk 中打开连接「{}」", asset.name)
                }
            }),
        })),
        Ok(Delivery::Pending) => resp_ok(rid, "pending", serde_json::json!({
            "asset_id": asset.id,
            "message": format!(
                "{}请求已发出但未确认送达：连接「{}」，请在应用中核对",
                if claim { "认领" } else { "打开" },
                asset.name
            ),
        })),
        Err(e) => resp_err(rid, e),
    }
}

// ---------------------------------------------------------------------------
// GUI 侧命令：强制释放 / 认领列表恢复（C14）
// ---------------------------------------------------------------------------

/// GUI 强制释放（横幅「释放」按钮）：asset_id 精确，不校验 lease。
#[tauri::command]
pub(crate) fn cli_force_release(app: tauri::AppHandle, asset_id: String) -> Result<bool, String> {
    let asset_id = asset_id.trim();
    if asset_id.is_empty() {
        return Ok(false);
    }
    let released = release_lease(asset_id, None, true);
    if released {
        let _ = app.emit("cli-release", serde_json::json!({
            "asset_id": asset_id, "id": asset_id,
        }));
    }
    Ok(released)
}

/// 旧前端入口 cli_claim_release 的实现：target 可为 asset_id 或连接名；
/// 名字多义时报错列候选 id，绝不按第一个同名释放（C02）。
pub(crate) fn force_release_by_target<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    target: &str,
) -> Result<bool, String> {
    let target = target.trim();
    if target.is_empty() {
        return Ok(false);
    }
    // 先按 asset_id 精确命中（不查库，锁定也能释放）
    if current_lease(target).is_some() {
        let released = release_lease(target, None, true);
        if released {
            let _ = app.emit("cli-release", serde_json::json!({
                "asset_id": target, "id": target,
            }));
        }
        return Ok(released);
    }
    let assets = with_store_state(state, |s| s.list(None).map_err(friendly))?;
    let asset = match resolve_asset(&assets, Some(target), None) {
        Ok(a) => a.clone(),
        Err(_) => match resolve_asset(&assets, None, Some(target)) {
            Ok(a) => a.clone(),
            Err(e) => {
                // 同名多义要把候选 id 告诉前端；纯找不到回 Ok(false) 不卡横幅
                if assets.iter().filter(|a| a.name == target).count() > 1 {
                    return Err(e);
                }
                return Ok(false);
            }
        },
    };
    let released = release_lease(&asset.id, None, true);
    if released {
        let _ = app.emit("cli-release", serde_json::json!({
            "asset_id": asset.id, "id": asset.id, "name": asset.name,
        }));
    }
    Ok(released)
}

/// 当前认领列表，供前端窗口重建后恢复只读镜像状态（C14）。
/// 不下发 lease_id（持有者凭证），只给资产/持有者标签/过期时间。
#[tauri::command]
pub(crate) fn cli_claims() -> Vec<serde_json::Value> {
    list_claims()
        .iter()
        .map(|l| {
            serde_json::json!({
                "asset_id": l.asset_id,
                "id": l.asset_id,
                "holder_label": l.label,
                "label": l.label,
                "since": l.since,
                "expires_at": l.expires_at,
            })
        })
        .collect()
}
