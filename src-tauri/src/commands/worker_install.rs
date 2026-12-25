//! 无人值守 Worker 真安装/卸载（GUI 侧执行层）。
//!
//! 单元内容与命令计划由 lm_core::automation_worker 生成（纯逻辑），
//! 本模块负责真落盘 + 真执行注册：
//! - macOS：写 ~/Library/LaunchAgents/com.lmdesk.worker.plist，
//!   launchctl bootout（容错）→ bootstrap → enable → kickstart；
//! - Linux：写 ~/.config/systemd/user/com.lmdesk.worker.service，
//!   systemctl --user daemon-reload → enable --now；
//! - Windows：写任务 XML（UTF-16LE+BOM，schtasks 要求），
//!   schtasks /Create /XML /F → /Run。
//! 任一步失败如实返回 Err（含命令与 stderr），不假成功；
//! install_verified 只在注册成功且回读到安装后新鲜心跳才置真，
//! 状态落 worker/install.json。卸载对称撤单元 + 删配置文件。
use crate::*;
use lm_core::automation_worker as aw;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub(crate) const WORKER_LABEL: &str = "com.lmdesk.worker";
/// GUI 让位/在线判定：Worker 心跳线程每 5 秒写，30 秒内算在线。
pub(crate) const WORKER_HEARTBEAT_FRESH_MS: i64 = 30_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
fn worker_dir() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("worker")
}
fn install_state_path() -> PathBuf { worker_dir().join("install.json") }
fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}
fn write_install_state(state: &Value) {
    let path = install_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp,
        serde_json::to_string_pretty(state).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub(crate) fn current_os() -> aw::WorkerOs {
    if cfg!(target_os = "macos") {
        aw::WorkerOs::MacOs
    } else if cfg!(windows) {
        aw::WorkerOs::Windows
    } else {
        aw::WorkerOs::Linux
    }
}
fn os_key(os: aw::WorkerOs) -> &'static str {
    match os {
        aw::WorkerOs::MacOs => "macos",
        aw::WorkerOs::Windows => "windows",
        aw::WorkerOs::Linux => "linux",
    }
}

/// lm-worker 二进制路径：LMDESK_WORKER_BIN 显式指定（开发/排查用，
/// 指定了就必须存在）优先，否则 GUI 同目录 sidecar（externalBin
/// 落点）。找不到如实报错，不拿 GUI exe 冒充 Worker。
pub(crate) fn worker_program_path() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("LMDESK_WORKER_BIN")
        .map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
    {
        if p.is_file() { return Ok(p); }
        return Err(format!(
            "LMDESK_WORKER_BIN 指向的 lm-worker 不存在：{}", p.display()));
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("无法定位当前程序路径：{e}"))?;
    let sidecar = exe.with_file_name(if cfg!(windows) {
        "lm-worker.exe"
    } else {
        "lm-worker"
    });
    if sidecar.is_file() {
        Ok(sidecar)
    } else {
        Err(format!(
            "未找到 lm-worker sidecar（{}）：正式安装包应随附，开发环境请先构建 crates/lm-worker 或设 LMDESK_WORKER_BIN",
            sidecar.display()))
    }
}

fn worker_config(program: &Path) -> aw::WorkerConfig {
    let home = crate::settings_backend::lmdesk_home();
    aw::WorkerConfig {
        label: WORKER_LABEL.into(),
        program: program.to_string_lossy().into_owned(),
        // --data-dir 显式钉住数据目录，Worker 不靠猜（与 GUI 同根）
        args: vec!["daemon".into(), "--data-dir".into(),
            home.to_string_lossy().into_owned()],
        workdir: home.to_string_lossy().into_owned(),
        log_path: home.join("logs").join("worker.log")
            .to_string_lossy().into_owned(),
        schedule: aw::WorkerSchedule::Interval { secs: 60 },
        schedule_id: String::new(),
    }
}

/// 计划里的 ~/ 与 %TEMP% 展开为真实路径。
fn expand_plan_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = crate::settings_backend::home_dir() {
            return home.join(rest);
        }
    }
    if let Some(rest) = raw.strip_prefix("%TEMP%\\")
        .or_else(|| raw.strip_prefix("%TEMP%/"))
    {
        return std::env::temp_dir().join(rest);
    }
    PathBuf::from(raw)
}

fn unit_path(os: aw::WorkerOs) -> PathBuf {
    match os {
        aw::WorkerOs::MacOs => expand_plan_path(
            &format!("~/Library/LaunchAgents/{WORKER_LABEL}.plist")),
        aw::WorkerOs::Linux => expand_plan_path(
            &format!("~/.config/systemd/user/{WORKER_LABEL}.service")),
        aw::WorkerOs::Windows => expand_plan_path(
            &format!("%TEMP%\\{WORKER_LABEL}.xml")),
    }
}

struct CmdOut { ok: bool, text: String }
fn run_cmd(program: &str, args: &[String]) -> CmdOut {
    match std::process::Command::new(program).args(args).output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout)
                .trim().to_string();
            let err = String::from_utf8_lossy(&out.stderr)
                .trim().to_string();
            if !err.is_empty() {
                if !text.is_empty() { text.push('\n'); }
                text.push_str(&err);
            }
            CmdOut { ok: out.status.success(), text }
        }
        Err(e) => CmdOut { ok: false,
            text: format!("无法执行 {program}：{e}") },
    }
}
/// 执行必须成功的注册命令，失败带命令与输出如实报错。
fn run_required(program: &str, args: &[String]) -> Result<String, String> {
    let out = run_cmd(program, args);
    if out.ok {
        Ok(out.text)
    } else {
        Err(format!("命令失败：{} {}{}",
            program, args.join(" "),
            if out.text.is_empty() { String::new() }
            else { format!("\n{}", out.text) }))
    }
}
fn gui_domain() -> Result<String, String> {
    let uid = run_required("/usr/bin/id", &["-u".into()])?;
    let uid = uid.trim();
    if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("无法取得当前用户 uid：{uid}"));
    }
    Ok(format!("gui/{uid}"))
}

/// Worker 心跳（worker/heartbeat.json）：(heartbeat_at_ms, pid)。
pub(crate) fn worker_heartbeat() -> Option<(i64, u64)> {
    let hb = read_json(&worker_dir().join("heartbeat.json"))?;
    let at = hb.get("heartbeat_at_ms").and_then(Value::as_i64)?;
    let pid = hb.get("pid").and_then(Value::as_u64).unwrap_or(0);
    Some((at, pid))
}
/// 独立 Worker 是否常驻在线（W04）：只有 daemon 模式、心跳新鲜、
/// 租约未过期、具备 schedule 能力、版本与 GUI 一致才算在线；
/// oneshot 退出后残留心跳不构成租约，GUI 不再让位漏派。
pub(crate) fn standalone_worker_online() -> bool {
    let Some(hb) = read_json(&worker_dir().join("heartbeat.json")) else {
        return false;
    };
    lm_core::worker_unattended::worker_lease_online(
        &hb, now_ms(), std::process::id() as u64,
        Some(env!("CARGO_PKG_VERSION")))
}

/// 已发布任务 id 集合（不论 Worker 是否在线）。
pub(crate) fn published_task_ids() -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(worker_dir().join("published")) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Some(id) = read_json(&p)
                .and_then(|v| v.get("task_id").and_then(Value::as_str)
                    .map(str::to_string))
                .filter(|s| !s.is_empty())
            {
                ids.insert(id);
            }
        }
    }
    ids
}

/// GUI 调度让位清单（W04）：Worker 常驻租约有效时，返回 Worker
/// 真能完整执行的已发布任务——启用、无不支持特性、无需凭证
/// 动作（B 档仅保管凭证、Worker 执行仍 skipped，不让位）、
/// 授权有效或 C 档无密钥。撤销记录损坏时 Worker 受限，
/// 返回 None 由 GUI 全部接管。Worker 不在线返回 None。
pub(crate) fn worker_owned_task_ids() -> Option<HashSet<String>> {
    if !standalone_worker_online() { return None; }
    use lm_core::worker_unattended as wu;
    // 撤销状态严格解析：损坏/不可读 → Worker 受限不执行，GUI 接管
    let revoked = match std::fs::read_to_string(
        worker_dir().join("revoked.json"))
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            wu::RevokedState::NotEstablished
        }
        Err(e) => wu::RevokedState::Unreadable(e.to_string()),
        Ok(text) => match wu::parse_revoked_ids_strict(&text) {
            Ok(ids) if ids.is_empty() => wu::RevokedState::Empty,
            Ok(ids) => wu::RevokedState::Loaded(ids),
            Err(e) => wu::RevokedState::ParseFailed(e),
        },
    };
    if revoked.restricted_reason().is_some() {
        return None;
    }
    let now = now_ms();
    let mut ids = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(worker_dir().join("published")) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Some(v) = read_json(&p) else { continue };
            let Ok(published) =
                serde_json::from_value::<wu::PublishedVersion>(v)
            else { continue };
            if !lm_core::worker_due::definition_enabled(
                &published.definition)
            {
                continue;
            }
            if !wu::unsupported_worker_features(&published.definition)
                .is_empty()
            {
                continue;
            }
            if !lm_core::worker_due::credential_actions(
                &published.definition).is_empty()
            {
                continue;
            }
            let grant = read_json(&worker_dir().join("grants")
                .join(format!("{}.json", published.task_id)))
                .and_then(|g| serde_json::from_value::<wu::Grant>(g).ok());
            let decision = wu::authorize_task_with_revoked_state(
                grant.as_ref(), &published, &revoked, now);
            if decision.is_authorized() {
                ids.insert(published.task_id);
            }
        }
    }
    Some(ids)
}

/// Worker 已认领的最近 slot（毫秒，claims.json 快照，W04）。
pub(crate) fn worker_claimed_slot_ms(task_id: &str) -> Option<i64> {
    read_json(&worker_dir().join("claims.json"))?
        .get(task_id)?.get("slot_ms")?.as_i64()
}

/// 登记 GUI 已决定执行的 slot（gui-claims.json）：Worker 跳过
/// 不大于该 slot 的时隙，防 GUI 接管后 Worker 再跑一遍。
pub(crate) fn record_gui_claim(task_id: &str, slot_secs: i64) {
    let path = worker_dir().join("gui-claims.json");
    let mut map = read_json(&path)
        .and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let slot_ms = slot_secs.saturating_mul(1000);
    let prev = map.get(task_id).and_then(Value::as_i64).unwrap_or(0);
    if slot_ms <= prev {
        return;
    }
    map.insert(task_id.to_string(), json!(slot_ms));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(
        &Value::Object(map)).unwrap_or_default()).is_ok()
    {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn windows_task_exists() -> bool {
    run_cmd("schtasks", &["/Query".into(), "/TN".into(),
        format!("LmDesk\\{WORKER_LABEL}")]).ok
}
fn unit_installed(os: aw::WorkerOs) -> bool {
    match os {
        // Windows 单元在任务计划程序里，XML 只是导入中间文件
        aw::WorkerOs::Windows => windows_task_exists(),
        _ => unit_path(os).is_file(),
    }
}

/// 安装状态（供 worker_status / automation_worker_plan 共用）。
/// install_verified 只认 install.json 里真验证过的记录，且单元
/// 与程序仍在；单元被外部删掉后自动降为未验证，不冒充。
pub(crate) fn worker_install_status_value() -> Value {
    let os = current_os();
    let state = read_json(&install_state_path()).unwrap_or(Value::Null);
    let installed = unit_installed(os);
    let program = worker_program_path();
    let verified = installed && program.is_ok()
        && state.get("install_verified").and_then(Value::as_bool)
            == Some(true);
    let (hb_at, hb_pid) = worker_heartbeat()
        .map(|(a, p)| (Some(a), Some(p))).unwrap_or((None, None));
    json!({
        "os": os_key(os),
        "label": WORKER_LABEL,
        "installed": installed,
        "install_verified": verified,
        "program": program.as_ref().map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| state.get("program")
                .and_then(Value::as_str).unwrap_or("").to_string()),
        "program_exists": program.is_ok(),
        "program_error": program.err(),
        "unit_path": unit_path(os).to_string_lossy(),
        "online": standalone_worker_online(),
        "heartbeat_at_ms": hb_at, "heartbeat_pid": hb_pid,
        "installed_at_ms": state.get("installed_at_ms"),
        "verified_at_ms": state.get("verified_at_ms"),
        "last_error": state.get("last_error"),
        "sleep_note": aw::SLEEP_DISCLAIMER,
    })
}

#[tauri::command]
pub(crate) fn worker_install_status() -> Value {
    worker_install_status_value()
}

/// 真安装并启动 Worker：写单元文件 → 执行系统注册命令 →
/// 回读心跳验证。失败如实 Err 并落 install.json 的 last_error。
#[tauri::command]
pub(crate) fn worker_install() -> Result<Value, String> {
    let os = current_os();
    let program = worker_program_path()?;
    let cfg = worker_config(&program);
    let plan = aw::install_plan(&cfg, os)
        .map_err(|e| format!("生成安装计划失败：{e}"))?;
    let started_ms = now_ms();
    let result = do_install(os, &cfg, &plan);
    match result {
        Ok(()) => {
            // 回读验证：等安装后心跳（kickstart/enable --now/Run
            // 已拉起，daemon 心跳线程 5 秒一写），最多等 10 秒。
            let mut verified = false;
            for _ in 0..20 {
                if let Some((at, pid)) = worker_heartbeat() {
                    if at >= started_ms - 1000
                        && pid != std::process::id() as u64
                        && now_ms() - at <= WORKER_HEARTBEAT_FRESH_MS
                    {
                        verified = true;
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            write_install_state(&json!({
                "installed": true, "install_verified": verified,
                "os": os_key(os), "label": WORKER_LABEL,
                "program": program.to_string_lossy(),
                "unit_path": unit_path(os).to_string_lossy(),
                "installed_at_ms": started_ms,
                "verified_at_ms": if verified { json!(now_ms()) }
                    else { Value::Null },
                "last_error": if verified { Value::Null } else {
                    json!("单元已注册但 10 秒内未收到 Worker 心跳，请查 logs/worker.log")
                },
            }));
            if verified {
                Ok(worker_install_status_value())
            } else {
                Err("Worker 单元已注册并启动，但 10 秒内未收到心跳，未验证成功；请查看数据目录 logs/worker.log".into())
            }
        }
        Err(e) => {
            write_install_state(&json!({
                "installed": unit_installed(os),
                "install_verified": false,
                "os": os_key(os), "label": WORKER_LABEL,
                "program": program.to_string_lossy(),
                "unit_path": unit_path(os).to_string_lossy(),
                "installed_at_ms": started_ms,
                "verified_at_ms": Value::Null,
                "last_error": e.clone(),
            }));
            Err(e)
        }
    }
}

fn do_install(os: aw::WorkerOs, cfg: &aw::WorkerConfig,
    plan: &aw::InstallPlan) -> Result<(), String> {
    // 日志目录先建好，单元 StandardOutPath 指向不存在目录会起不来
    let home = crate::settings_backend::lmdesk_home();
    std::fs::create_dir_all(home.join("logs")).map_err(friendly)?;
    std::fs::create_dir_all(worker_dir()).map_err(friendly)?;
    for (raw_path, content) in &plan.files {
        let path = expand_plan_path(raw_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(friendly)?;
        }
        if os == aw::WorkerOs::Windows
            && path.extension().and_then(|x| x.to_str()) == Some("xml")
        {
            // schtasks /XML 要求 UTF-16（XML 声明亦为 UTF-16）
            let mut bytes = vec![0xFF, 0xFE];
            for u in content.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            std::fs::write(&path, bytes).map_err(friendly)?;
        } else {
            std::fs::write(&path, content).map_err(friendly)?;
        }
    }
    let unit = unit_path(os);
    match os {
        aw::WorkerOs::MacOs => {
            let domain = gui_domain()?;
            // 旧单元先 bootout（没装过会失败，容错），再 bootstrap
            let _ = run_cmd("launchctl",
                &["bootout".into(), domain.clone(),
                  unit.to_string_lossy().into_owned()]);
            run_required("launchctl",
                &["bootstrap".into(), domain.clone(),
                  unit.to_string_lossy().into_owned()])?;
            run_required("launchctl",
                &["enable".into(), format!("{domain}/{WORKER_LABEL}")])?;
            run_required("launchctl",
                &["kickstart".into(), "-k".into(),
                  format!("{domain}/{WORKER_LABEL}")])?;
        }
        aw::WorkerOs::Linux => {
            // 先停 oneshot timer 形态，防与常驻 daemon 双跑（容错）
            let _ = run_cmd("systemctl", &["--user".into(),
                "disable".into(), "--now".into(),
                format!("{WORKER_LABEL}.timer")]);
            run_required("systemctl",
                &["--user".into(), "daemon-reload".into()])?;
            run_required("systemctl", &["--user".into(),
                "enable".into(), "--now".into(),
                format!("{WORKER_LABEL}.service")])?;
        }
        aw::WorkerOs::Windows => {
            run_required("schtasks", &["/Create".into(), "/TN".into(),
                format!("LmDesk\\{WORKER_LABEL}"), "/XML".into(),
                unit.to_string_lossy().into_owned(), "/F".into()])?;
            run_required("schtasks", &["/Run".into(), "/TN".into(),
                format!("LmDesk\\{WORKER_LABEL}")])?;
        }
    }
    let _ = cfg;
    Ok(())
}

/// 真卸载：撤系统单元 + 删单元/配置文件。单元不存在时幂等成功，
/// 真失败收集后如实 Err。
#[tauri::command]
pub(crate) fn worker_uninstall() -> Result<Value, String> {
    let os = current_os();
    let mut errors: Vec<String> = Vec::new();
    let home = crate::settings_backend::lmdesk_home();
    match os {
        aw::WorkerOs::MacOs => {
            if let Ok(domain) = gui_domain() {
                let out = run_cmd("launchctl", &["bootout".into(),
                    format!("{domain}/{WORKER_LABEL}")]);
                // 未加载时 bootout 报错属正常（单元文件还在则删文件）
                if !out.ok && unit_path(os).is_file()
                    && !out.text.contains("No such process")
                    && !out.text.contains("not loaded")
                {
                    errors.push(format!("launchctl bootout 失败：{}", out.text));
                }
            }
        }
        aw::WorkerOs::Linux => {
            for unit in [format!("{WORKER_LABEL}.service"),
                         format!("{WORKER_LABEL}.timer")] {
                let out = run_cmd("systemctl", &["--user".into(),
                    "disable".into(), "--now".into(), unit.clone()]);
                if !out.ok
                    && !out.text.contains("not loaded")
                    && !out.text.contains("does not exist")
                    && !out.text.contains("No such file")
                {
                    errors.push(format!(
                        "systemctl disable {unit} 失败：{}", out.text));
                }
            }
        }
        aw::WorkerOs::Windows => {
            if windows_task_exists() {
                let _ = run_cmd("schtasks", &["/End".into(), "/TN".into(),
                    format!("LmDesk\\{WORKER_LABEL}")]);
                if let Err(e) = run_required("schtasks",
                    &["/Delete".into(), "/TN".into(),
                      format!("LmDesk\\{WORKER_LABEL}"), "/F".into()])
                {
                    errors.push(e);
                }
            }
        }
    }
    // 删单元与配置文件（daemon + oneshot 两种形态一并清）
    let mut files = vec![unit_path(os), home.join("worker-config.json")];
    if os == aw::WorkerOs::Linux {
        files.push(expand_plan_path(
            &format!("~/.config/systemd/user/{WORKER_LABEL}.timer")));
    }
    for f in files {
        if f.exists() {
            if let Err(e) = std::fs::remove_file(&f) {
                errors.push(format!("删除 {} 失败：{e}", f.display()));
            }
        }
    }
    if os == aw::WorkerOs::Linux {
        let _ = run_cmd("systemctl",
            &["--user".into(), "daemon-reload".into()]);
    }
    write_install_state(&json!({
        "installed": unit_installed(os), "install_verified": false,
        "os": os_key(os), "label": WORKER_LABEL,
        "unit_path": unit_path(os).to_string_lossy(),
        "installed_at_ms": Value::Null, "verified_at_ms": Value::Null,
        "last_error": if errors.is_empty() { Value::Null }
            else { json!(errors.join("；")) },
    }));
    if errors.is_empty() {
        Ok(worker_install_status_value())
    } else {
        Err(errors.join("；"))
    }
}
