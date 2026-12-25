//! doctor 离线诊断（审计 C11）：本地检查，不发 IPC、不依赖 GUI。
use super::{data_dir_with_source, PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::path::Path;

// ---------- doctor（C11 离线诊断） ----------

fn heartbeat_age_secs(dir: &Path) -> Option<u64> {
    let candidates = [
        "heartbeat",
        "heartbeat.json",
        "service-heartbeat",
        "service.json",
        "alive",
    ];
    let mut newest: Option<std::time::SystemTime> = None;
    for name in candidates {
        if let Ok(meta) = std::fs::metadata(dir.join(name)) {
            if let Ok(mtime) = meta.modified() {
                newest = Some(match newest {
                    Some(n) if n > mtime => n,
                    _ => mtime,
                });
            }
        }
    }
    newest.map(|t| t.elapsed().map(|d| d.as_secs()).unwrap_or(0))
}

/// 本地检查，返回 (JSON 报告, 是否全部通过)。不发 IPC，快速返回。
pub fn doctor() -> (Value, bool) {
    let (data, source) = data_dir_with_source();
    let dir = data.join("cli");
    let mut checks: Vec<Value> = Vec::new();
    let mut push = |name: &str, ok: bool, detail: String| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    };
    push(
        "版本",
        true,
        format!("lmdesk-cli {}（协议 v{PROTOCOL_VERSION}）", env!("CARGO_PKG_VERSION")),
    );
    let unresolved = source.starts_with("无法解析");
    push(
        "数据目录",
        !unresolved,
        format!("{}（来源：{source}）", data.display()),
    );
    let token_path = dir.join("token");
    let token_meta = std::fs::metadata(&token_path).ok();
    push(
        "token 文件",
        token_meta.as_ref().map(|m| m.len() > 0).unwrap_or(false),
        match &token_meta {
            Some(m) if m.len() > 0 => format!("存在：{}", token_path.display()),
            Some(_) => format!("为空：{}（应用未正常启动？）", token_path.display()),
            None => format!(
                "不存在：{}（应用未运行，或数据目录不对）",
                token_path.display()
            ),
        },
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = token_meta.as_ref().map(|m| m.permissions().mode() & 0o777);
        push(
            "token 权限",
            mode == Some(0o600),
            match mode {
                Some(m) => format!("{m:03o}（应为 600）"),
                None => "无 token 文件，无法检查".into(),
            },
        );
    }
    let ipc_writable = std::fs::create_dir_all(dir.join("requests")).is_ok()
        && std::fs::create_dir_all(dir.join("responses")).is_ok()
        && {
            let probe = dir.join(".doctor-probe");
            let ok = std::fs::write(&probe, b"").is_ok();
            let _ = std::fs::remove_file(&probe);
            ok
        };
    push(
        "IPC 目录可写",
        ipc_writable,
        dir.display().to_string(),
    );
    match heartbeat_age_secs(&dir) {
        Some(age) => push(
            "服务心跳",
            age <= 120,
            format!("心跳文件 {age} 秒前更新{}", if age > 120 { "（已过期，应用可能未运行）" } else { "" }),
        ),
        None => push(
            "服务心跳",
            false,
            "未发现心跳文件（应用未运行，或旧版本未写心跳）".into(),
        ),
    }
    push("协议版本", true, format!("v{PROTOCOL_VERSION}"));
    let all_ok = checks.iter().all(|c| c["ok"].as_bool() == Some(true));
    (
        json!({"ok": all_ok, "version": env!("CARGO_PKG_VERSION"),
               "protocol": PROTOCOL_VERSION, "data_dir": data.display().to_string(),
               "checks": checks}),
        all_ok,
    )
}

