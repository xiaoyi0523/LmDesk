//! 文件 IPC 轮询（C13）：原子消费、请求校验、单实例锁、过期/配额清理。
//!
//! 原子消费：请求文件先 rename 到 processing/ 再读。rename 成功即独占——
//! 另一个进程/实例再 rename 同一源文件必然失败（源已不存在）而跳过。
//! 客户端超时后若请求已进 processing，不会被重复执行：它只会被处理一次
//! 并写响应（客户端已放弃则响应由过期清理回收），状态对客户端是 unknown
//! 而非默默重跑。处理中途崩溃留下的 processing 残留只清理不重执行，
//! 同理防 open/claim/send 被重复触发。

use super::*;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// 单个请求文件大小上限（256KB），超限不读入内存直接拒绝。
pub(crate) const MAX_REQUEST_BYTES: u64 = 256 * 1024;
/// 请求 ts 有效窗口（秒）：必填，且与本机时间差在 60 秒内。
const TS_WINDOW_SECS: i64 = 60;
/// 响应/processing 残留保留时长（秒），超时清理。
const RESPONSE_TTL_SECS: u64 = 5 * 60;
/// 请求目录配额：文件数上限，超出删最旧（先删已过期）。
const MAX_PENDING_REQUESTS: usize = 200;

/// 校验请求 JSON 并转成 CliRequest。纯函数便于单测。
/// v 必填为 1；兼容旧客户端 {id,kind,pid} 字段名（无 v 时按旧协议映射，
/// 但 ts/uuid/token 校验一律不放宽）。token 本身在此只透传，校验在轮询层。
pub(crate) fn validate_request_json(
    req: &serde_json::Value,
    now: i64,
) -> Result<CliRequest, String> {
    let legacy = req.get("v").is_none();
    if let Some(v) = req.get("v") {
        if v.as_u64() != Some(PROTOCOL_VERSION) {
            return Err(format!(
                "不支持的协议版本 v={}，本应用支持 v={PROTOCOL_VERSION}，请升级 CLI",
                v
            ));
        }
    }
    let request_id = req
        .get("request_id")
        .or_else(|| req.get("id"))
        .and_then(|v| v.as_str())
        .ok_or("请求缺少 request_id")?
        .to_string();
    if uuid::Uuid::parse_str(&request_id).is_err() {
        return Err("request_id 不是合法 UUID".into());
    }
    let ts = req
        .get("ts")
        .and_then(|v| v.as_i64())
        .ok_or("请求缺少 ts（Unix 秒）")?;
    if (now - ts).abs() > TS_WINDOW_SECS {
        return Err("请求已过期（ts 超出 60 秒窗口），请重试".into());
    }
    let cmd = req
        .get("cmd")
        .or_else(|| req.get("kind"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("请求缺少 cmd")?
        .to_string();
    let _ = legacy;
    let opt_str = |key: &str| {
        req.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Ok(CliRequest {
        cmd,
        // arg 保留原文（send 文本可能带首尾空格语义，只判空时 trim）
        arg: req.get("arg").and_then(|v| v.as_str()).map(str::to_string),
        asset_id: opt_str("asset_id"),
        lease_id: opt_str("lease_id"),
        label: opt_str("label").or_else(|| {
            req.get("pid")
                .and_then(|v| v.as_u64())
                .filter(|p| *p > 0)
                .map(|p| format!("CLI 进程 {p}"))
        }),
        request_id,
        ts,
        token: req.get("token").and_then(|v| v.as_str()).map(str::to_string),
    })
}

/// 原子消费一个请求文件：rename 到 processing/ 后返回新路径。
/// rename 失败（已被其他实例取走/文件消失）返回 None，调用方跳过。
pub(crate) fn consume_request(path: &Path, processing_dir: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    // 目标名带 pid 防同名覆盖；源文件 rename 的原子性保证只有一个赢家
    let dest = processing_dir.join(format!("{stem}.{}.json", std::process::id()));
    std::fs::rename(path, &dest).ok().map(|_| dest)
}

fn file_age_secs(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    std::time::SystemTime::now()
        .duration_since(modified)
        .ok()
        .map(|d| d.as_secs())
}

/// 清理目录中超过 ttl 的文件；返回删除数。
fn prune_expired(dir: &Path, ttl_secs: u64) -> usize {
    let mut removed = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && file_age_secs(&path).map(|a| a > ttl_secs).unwrap_or(false) {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    removed
}

/// 请求目录配额：先删 mtime 已超 ts 窗口的残留，仍超上限删最旧。
fn prune_request_quota(req_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(req_dir) else { return };
    let mut files: Vec<(u64, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| (file_age_secs(&p).unwrap_or(0), p))
        .collect();
    // 已过期的先清（正常请求 400ms 内就被消费，>60s 的必是残留）
    files.retain(|(age, p)| {
        if *age > TS_WINDOW_SECS as u64 {
            let _ = std::fs::remove_file(p);
            false
        } else {
            true
        }
    });
    if files.len() > MAX_PENDING_REQUESTS {
        files.sort_by_key(|(age, _)| std::cmp::Reverse(*age));
        for (_, p) in files.iter().take(files.len() - MAX_PENDING_REQUESTS) {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(unix)]
fn set_private(path: &Path, dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if dir { 0o700 } else { 0o600 };
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}
#[cfg(not(unix))]
fn set_private(_path: &Path, _dir: bool) {}

/// pid 是否存活（best-effort）：Unix 用 kill -0，Windows 无廉价判断，
/// 靠锁文件心跳新鲜度兜底（见 acquire_poller_lock）。
fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// 单实例 poller 锁：锁文件存 pid，持有者每轮刷新 mtime 心跳。
/// 已有锁且 pid 存活、心跳新鲜（<10s）时返回 false，第二个实例不轮询；
/// 锁过期（持有者已死/心跳停）则接管。create_new 保证只有一个赢家。
fn acquire_poller_lock(lock_path: &Path) -> bool {
    let my_pid = std::process::id();
    let write_lock = |path: &Path| -> bool {
        use std::io::Write as _;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut f) => {
                let _ = writeln!(f, "{my_pid}");
                true
            }
            Err(_) => false,
        }
    };
    if write_lock(lock_path) {
        return true;
    }
    let holder_pid = std::fs::read_to_string(lock_path)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .unwrap_or(0);
    if holder_pid == my_pid {
        return true;
    }
    let fresh = file_age_secs(lock_path).map(|a| a < 10).unwrap_or(false);
    if fresh && pid_alive(holder_pid) {
        return false;
    }
    // 持有者已死或心跳停：把旧锁原子挪走再抢，抢不到说明别人先接管
    let stale = lock_path.with_extension(format!("stale.{my_pid}"));
    if std::fs::rename(lock_path, &stale).is_err() {
        return false;
    }
    let _ = std::fs::remove_file(&stale);
    write_lock(lock_path)
}

fn heartbeat(lock_path: &Path) {
    // 刷新 mtime：重写 pid（内容不变），失败不致命，下一轮再试
    let _ = std::fs::write(lock_path, format!("{}\n", std::process::id()));
}

fn write_response(resp_dir: &Path, request_id: &str, resp: &serde_json::Value) {
    if std::fs::create_dir_all(resp_dir).is_err() {
        return;
    }
    let tmp = resp_dir.join(format!("{request_id}.json.tmp.{}", std::process::id()));
    if std::fs::write(&tmp, resp.to_string()).is_ok() {
        set_private(&tmp, false);
        let _ = std::fs::rename(&tmp, resp_dir.join(format!("{request_id}.json")));
    }
}

/// 处理一个已被原子消费的请求文件，写响应后删除 processing 文件。
fn process_consumed<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    consumed: &Path,
    resp_dir: &Path,
) {
    let stem = consumed
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // 文件名形如 <request_id>.<pid>，取首段作兜底响应 id（须为 UUID）
    let fallback_id = stem
        .split('.')
        .next()
        .filter(|s| uuid::Uuid::parse_str(s).is_ok())
        .map(str::to_string);

    let size = std::fs::metadata(consumed).map(|m| m.len()).unwrap_or(0);
    if size > MAX_REQUEST_BYTES {
        if let Some(id) = &fallback_id {
            write_response(resp_dir, id, &resp_err(id, "请求过大（超过 256KB 上限）"));
        }
        let _ = std::fs::remove_file(consumed);
        return;
    }
    let mut text = String::new();
    let read_ok = std::fs::File::open(consumed)
        .and_then(|f| f.take(MAX_REQUEST_BYTES + 1).read_to_string(&mut text))
        .is_ok();
    let _ = std::fs::remove_file(consumed);
    if !read_ok {
        return;
    }
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(&text);
    let req = match parsed {
        Ok(v) => match validate_request_json(&v, now_secs()) {
            Ok(r) => r,
            Err(e) => {
                if let Some(id) = &fallback_id {
                    write_response(resp_dir, id, &resp_err(id, e));
                }
                return;
            }
        },
        Err(_) => {
            if let Some(id) = &fallback_id {
                write_response(resp_dir, id, &resp_err(id, "请求不是合法 JSON"));
            }
            return;
        }
    };
    // 鉴权：无令牌/错令牌拒绝（本机任意进程写文件不能冒充 CLI）
    let resp = if !settings_backend::cli_token_valid(req.token.as_deref()) {
        eprintln!("[LmDesk] CLI 请求鉴权失败已拒绝：cmd={}", req.cmd);
        resp_err(&req.request_id, "CLI 鉴权失败：令牌无效，请确认 LmDesk 正在运行后重试")
    } else {
        // 日志只记命令类别与 request_id，不记 arg 文本（可能含敏感输入）
        eprintln!("[LmDesk] CLI 请求：cmd={} request_id={}", req.cmd, req.request_id);
        handle_cli_request(app, state, &req)
    };
    write_response(resp_dir, &req.request_id, &resp);
}

/// CLI 请求轮询线程：单实例（锁文件+pid+心跳），第二个实例只等待接管
/// 不轮询，避免 GUI 与 worker 双跑重复执行。应用常驻期间一直跑。
pub(crate) fn spawn_cli_request_poller<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: AppState,
) {
    std::thread::spawn(move || loop {
        let base = lm_cli::cli_dir();
        let req_dir = base.join("requests");
        let resp_dir = base.join("responses");
        let processing_dir = base.join("processing");
        for dir in [&base, &req_dir, &resp_dir, &processing_dir] {
            let _ = std::fs::create_dir_all(dir);
            set_private(dir, true);
        }
        // token 文件权限 0600（Unix），每轮接管时收紧一次
        set_private(&settings_backend::cli_token_path(), false);

        let lock_path = base.join("poller.lock");
        if !acquire_poller_lock(&lock_path) {
            eprintln!("[LmDesk] CLI poller 已有实例在运行，本实例不轮询");
            std::thread::sleep(std::time::Duration::from_secs(30));
            continue;
        }
        let mut tick: u64 = 0;
        loop {
            tick += 1;
            if tick % 12 == 1 {
                heartbeat(&lock_path);
            }
            // 每 ~30 秒做一轮清理：响应过期、processing 残留、请求配额
            if tick % 75 == 1 {
                prune_expired(&resp_dir, RESPONSE_TTL_SECS);
                prune_expired(&processing_dir, RESPONSE_TTL_SECS);
                prune_request_quota(&req_dir);
            }
            if let Ok(entries) = std::fs::read_dir(&req_dir) {
                let mut paths: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                    .collect();
                paths.sort();
                for path in paths {
                    // 原子消费：rename 失败 = 已被取走，跳过不重复执行
                    if let Some(consumed) = consume_request(&path, &processing_dir) {
                        process_consumed(&app, &state, &consumed, &resp_dir);
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    });
}
