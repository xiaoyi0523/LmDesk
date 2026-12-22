//! 命令层分组：ssh（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

/// 从 extra.config / extra 顶层按多个候选键取非空字符串。
pub(crate) fn asset_cfg_str(asset: &Asset, keys: &[&str]) -> Option<String> {
    let cfg = asset.extra.get("config");
    for key in keys {
        for value in [cfg.and_then(|c| c.get(key)), asset.extra.get(key)] {
            if let Some(text) = value.and_then(|v| v.as_str()) {
                let text = text.trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
    }
    None
}

/// 凭据引用 id（config.credentialId / extra.credential_id）：指向另一条
/// SSH 连接资产，材料由 ssh_params_with_settings_state 从连接库解析注入。
pub(crate) fn ssh_credential_id(asset: &Asset) -> Option<String> {
    asset_cfg_str(asset, &["credentialId", "credential_id"])
}

/// 把一条 SSH 资产的认证材料抽成凭据（凭据引用解析用）。
pub(crate) fn credential_from_asset(asset: &Asset) -> lm_ssh::SshCredential {
    let extra_str = |key: &str| {
        asset
            .extra
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    lm_ssh::SshCredential {
        username: asset
            .username
            .clone()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty()),
        password: asset.password.clone().filter(|v| !v.is_empty()),
        private_key_path: extra_str("private_key_path"),
        private_key_pem: extra_str("private_key_pem"),
        private_key_passphrase: extra_str("private_key_passphrase"),
        mfa_code: asset_cfg_str(asset, &["mfaCode", "mfa_code"]),
    }
}

pub(crate) fn ssh_params(asset: &Asset) -> Result<lm_ssh::SshParams, String> {
    let mut p = lm_ssh::SshParams::new(
        asset.host.clone().ok_or("SSH 连接缺少主机")?,
        asset.username.clone().unwrap_or_default(),
    );
    if let Some(port) = asset.port {
        p.port = port;
    }
    p.password = asset.password.clone();
    if let Some(k) = asset.extra.get("private_key_path").and_then(|v| v.as_str()) {
        p.private_key_path = Some(k.to_string());
    }
    // 配置编辑器「私钥」填 PEM 内容时存 extra.private_key_pem，口令存 private_key_passphrase
    if p.private_key_path.is_none() {
        if let Some(pem) = asset.extra.get("private_key_pem").and_then(|v| v.as_str()) {
            if !pem.trim().is_empty() {
                p.private_key_pem = Some(pem.to_string());
            }
        }
    }
    if let Some(pass) = asset
        .extra
        .get("private_key_passphrase")
        .and_then(|v| v.as_str())
    {
        if !pass.is_empty() {
            p.private_key_passphrase = Some(pass.to_string());
        }
    }
    // 认证方式真消费：config.authMode（password/key/mfa/credential/agent/none）
    if let Some(mode) = asset_cfg_str(asset, &["authMode", "auth_mode", "ssh_auth_mode"]) {
        p.auth_mode = lm_ssh::SshAuthMode::parse(&mode).map_err(|e| e.to_string())?;
    }
    // SSH Agent socket（空则 lm-ssh 用 SSH_AUTH_SOCK / Windows 默认管道）
    p.agent_socket = asset_cfg_str(asset, &["agentSocket", "agent_socket", "ssh_agent_socket"]);
    // MFA 一次性验证码（keyboard-interactive 应答）：config.mfaCode 为准，
    // 旧形态 extra.mfa.code 兜底（前端保存双写，见 AssetConfigEditor）。
    p.mfa_code = asset_cfg_str(asset, &["mfaCode", "mfa_code"]).or_else(|| {
        asset.extra.get("mfa").and_then(|m| m.get("code"))
            .and_then(|v| v.as_str()).map(str::trim)
            .filter(|v| !v.is_empty()).map(str::to_string)
    });
    // Agent 转发：config.agentForward / extra.agent_forwarding 双写任一为真
    p.agent_forwarding = asset.extra.get("config")
        .and_then(|c| c.get("agentForward")).and_then(|v| v.as_bool()).unwrap_or(false)
        || asset.extra.get("agent_forwarding").and_then(|v| v.as_bool()).unwrap_or(false);
    // 内联凭据 extra.credential / config.credential（credentialId 引用
    // 由 ssh_params_with_settings_state 解析，这里不查连接库）
    let inline = asset
        .extra
        .get("credential")
        .filter(|v| v.is_object())
        .or_else(|| {
            asset
                .extra
                .get("config")
                .and_then(|c| c.get("credential"))
                .filter(|v| v.is_object())
        });
    if let Some(inline) = inline {
        p.credential = lm_ssh::SshCredential::from_json(inline);
    }
    Ok(p)
}

/// 读全局设置原始值（连接库未解锁返回 None）。
pub(crate) fn read_global_setting(state: &AppState, key: &str) -> Option<String> {
    state.store.lock().ok().and_then(|guard| {
        guard
            .as_ref()
            .and_then(|store| store.setting_get(key).ok().flatten())
    })
}

/// 设置值解析为 u64：兼容 JSON 字符串（"15"）、JSON 数字（15）与裸数字。
pub(crate) fn parse_setting_u64(raw: Option<&str>) -> Option<u64> {
    let raw = raw?.trim();
    if let Ok(n) = raw.parse::<u64>() {
        return Some(n);
    }
    match serde_json::from_str::<serde_json::Value>(raw).ok()? {
        serde_json::Value::Number(n) => n.as_u64(),
        serde_json::Value::String(t) => t.trim().parse().ok(),
        _ => None,
    }
}

/// SSH 连接参数 + 全局设置真下发：连接超时/心跳间隔。
/// 优先级：连接自身 extra.config（timeout/keepAlive）> 设置页全局（ssh/SSH/*）> 默认 15/30。
pub(crate) fn ssh_params_with_settings_state(
    state: &AppState,
    asset: &Asset,
) -> Result<lm_ssh::SshParams, String> {
    let mut p = ssh_params(asset)?;
    let cfg = asset.extra.get("config");
    let cfg_u64 = |key: &str| -> Option<u64> {
        cfg.and_then(|c| c.get(key)).and_then(|v| {
            v.as_u64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
        })
    };
    if let Some(t) = cfg_u64("timeout")
        .or_else(|| parse_setting_u64(read_global_setting(state, "setting:ssh/SSH/连接超时（秒）").as_deref()))
    {
        if t > 0 {
            p.connect_timeout_secs = t;
        }
    }
    if let Some(k) = cfg_u64("keepAlive")
        .or_else(|| parse_setting_u64(read_global_setting(state, "setting:ssh/SSH/心跳间隔（秒）").as_deref()))
    {
        p.keepalive_interval_secs = k; // 0 = 关闭心跳
    }
    // 凭据引用：credentialId 指向另一条 SSH 连接资产，抽其认证材料注入。
    // 找不到/类型不对/无材料都明确报错，不静默拿空凭据去连。
    if p.credential.is_none() {
        if let Some(credential_id) = ssh_credential_id(asset) {
            if credential_id == asset.id {
                return Err("SSH 凭据引用不能指向连接自身，请重新选择凭据".to_string());
            }
            let found = with_store_state(state, |store| {
                store.get(&credential_id).map_err(|e| e.to_string())
            })?;
            let found = found.ok_or_else(|| {
                format!("SSH 凭据所选连接不存在（id={credential_id}，可能已被删除），请重新选择凭据")
            })?;
            if found.kind != AssetKind::Ssh {
                return Err(format!(
                    "SSH 凭据所选连接「{}」不是 SSH 连接（类型 {}），请重新选择",
                    found.name,
                    found.kind.as_str()
                ));
            }
            let credential = credential_from_asset(&found);
            if credential.is_empty() {
                return Err(format!(
                    "SSH 凭据「{}」没有可用的密码/私钥/MFA 材料，请先补齐该连接的认证信息",
                    found.name
                ));
            }
            p.credential = Some(credential);
            if p.auth_mode == lm_ssh::SshAuthMode::Auto {
                p.auth_mode = lm_ssh::SshAuthMode::Credential;
            }
        }
    }
    // 主机密钥真校验 + 跳板机链（ProxyJump）
    apply_host_key_policy(&mut p);
    p.jump_hosts = resolve_jump_hosts(state, asset)?;
    for jump in &mut p.jump_hosts {
        apply_host_key_policy(jump);
    }
    Ok(p)
}

/// 主机密钥信任库路径与审计日志路径。
pub(crate) fn host_key_store_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("host_keys.json")
}
pub(crate) fn host_key_audit_path() -> PathBuf {
    crate::settings_backend::lmdesk_home().join("host_key_audit.log")
}
pub(crate) fn load_host_key_store() -> lm_ssh::HostKeyStore {
    lm_ssh::HostKeyStore::load(&host_key_store_path())
}

/// 按信任库给连接参数设策略：已信任 Strict(指纹)，未知/变更 RejectAll
/// （连接层返回 HOST_KEY_UNKNOWN/CHANGED 结构化错误，前端弹窗确认后重试）。
pub(crate) fn apply_host_key_policy(params: &mut lm_ssh::SshParams) {
    let store = load_host_key_store();
    params.host_key_policy = match store.find(&params.host, params.port) {
        Some(record) => lm_ssh::HostKeyPolicy::Strict {
            expected_fingerprint: record.fingerprint.clone(),
        },
        None => lm_ssh::HostKeyPolicy::RejectAll,
    };
}

/// 解析跳板机链：config.jumpHosts（资产 id 数组或对象数组）优先，
/// 其次 config.proxyJump 字符串（逗号分隔 user@host[:port] 或资产 id）。
/// 每跳独立凭据（资产引用时抽该资产材料）。
pub(crate) fn resolve_jump_hosts(
    state: &AppState,
    asset: &Asset,
) -> Result<Vec<lm_ssh::SshParams>, String> {
    let cfg = asset.extra.get("config");
    let mut jumps: Vec<lm_ssh::SshParams> = Vec::new();
    let from_asset_id = |id: &str| -> Result<lm_ssh::SshParams, String> {
        let found = with_store_state(state, |store| store.get(id).map_err(|e| e.to_string()))?
            .ok_or_else(|| format!("跳板机连接不存在（id={id}），请重新选择"))?;
        if found.kind != AssetKind::Ssh {
            return Err(format!("跳板机「{}」不是 SSH 连接", found.name));
        }
        if found.id == asset.id {
            return Err("跳板机不能是连接自身（循环引用）".into());
        }
        ssh_params(&found)
    };
    if let Some(list) = cfg.and_then(|c| c.get("jumpHosts")).and_then(|v| v.as_array()) {
        for item in list {
            match item {
                serde_json::Value::String(id) if !id.trim().is_empty() => {
                    jumps.push(from_asset_id(id.trim())?);
                }
                serde_json::Value::Object(obj) => {
                    if let Some(id) = obj.get("assetId").or_else(|| obj.get("id")).and_then(|v| v.as_str()).filter(|v| !v.trim().is_empty()) {
                        jumps.push(from_asset_id(id.trim())?);
                    } else {
                        let host = obj.get("host").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                        if host.is_empty() {
                            return Err("跳板机缺少主机".into());
                        }
                        let user = obj.get("username").or_else(|| obj.get("user"))
                            .and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                        let mut jump = lm_ssh::SshParams::new(host, user);
                        jump.port = obj.get("port").and_then(|v| v.as_u64()).and_then(|v| u16::try_from(v).ok()).unwrap_or(22);
                        jump.password = obj.get("password").and_then(|v| v.as_str()).map(str::to_string);
                        jump.private_key_path = obj.get("privateKeyPath").or_else(|| obj.get("private_key_path"))
                            .and_then(|v| v.as_str()).map(str::to_string);
                        jumps.push(jump);
                    }
                }
                _ => {}
            }
        }
        return Ok(jumps);
    }
    if let Some(text) = asset_cfg_str(asset, &["proxyJump", "proxy_jump", "jumpHostsText"]) {
        for part in text.split(',').map(str::trim).filter(|v| !v.is_empty()) {
            if part.contains('@') || part.contains(':') {
                let (user, hostport) = match part.rsplit_once('@') {
                    Some((u, h)) => (u.to_string(), h),
                    None => (asset.username.clone().unwrap_or_default(), part),
                };
                let (host, port) = match hostport.rsplit_once(':') {
                    Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse::<u16>().unwrap()),
                    _ => (hostport.to_string(), 22),
                };
                let mut jump = lm_ssh::SshParams::new(host, user);
                jump.port = port;
                jumps.push(jump);
            } else {
                jumps.push(from_asset_id(part)?);
            }
        }
    }
    Ok(jumps)
}

/// 登录后自动执行命令（config.autoCommands + config.initCommands，每行一条）。
pub(crate) fn ssh_auto_commands(asset: &Asset) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["autoCommands", "initCommands"] {
        if let Some(text) = asset_cfg_str(asset, &[key]) {
            out.extend(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string));
        }
    }
    out
}

#[tauri::command]
pub(crate) async fn ssh_exec(state: State<'_, AppState>, asset: Asset, command: String) -> Result<lm_ssh::ExecOutput, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.exec_command(&command).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn ssh_metrics(state: State<'_, AppState>, asset: Asset) -> Result<lm_ssh::ServerMetrics, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.collect_metrics().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn ssh_sftp_list(state: State<'_, AppState>, asset: Asset, remote_dir: String) -> Result<Vec<lm_ssh::SftpEntry>, String> {
    let conn = ssh_conn(&state, &asset).await?;
    conn.sftp_list(&remote_dir).await.map_err(friendly)
}

/// 列出 SSH Agent 中的身份（算法 + SHA256 指纹），供前端确认 Agent
/// 已加载密钥。socket 为空用 SSH_AUTH_SOCK / Windows OpenSSH 默认管道。
#[tauri::command]
pub(crate) async fn ssh_agent_identities(socket: Option<String>) -> Result<Vec<String>, String> {
    let socket = socket
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    lm_ssh::agent_identities(socket).await.map_err(friendly)
}
