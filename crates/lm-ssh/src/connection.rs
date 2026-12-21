//! SshConnection：连接、exec、打开终端。

use super::*;

/// 已认证的 SSH 连接。内部 Handle 可并发开多个 channel。
/// Handle 用 RwLock 包裹：绝大多数方法是 &self（读锁并发），只有
/// tcpip_forward 需要 &mut（写锁独占，远程隧道启动时短暂持有）。
pub struct SshConnection {
    pub(crate) handle: tokio::sync::RwLock<Handle<Handler>>,
    pub(crate) fingerprint: Arc<Mutex<Option<String>>>,
    pub(crate) remote_registry: RemoteTunnelRegistry,
    pub(crate) agent_forwarding: bool,
    pub params_host: String,
}

impl SshConnection {
    pub async fn connect(params: &SshParams) -> Result<Self> {
        params.validate()?;
        let fingerprint = Arc::new(Mutex::new(None));
        let remote_registry: RemoteTunnelRegistry = Arc::new(Mutex::new(HashMap::new()));
        let handler = Handler {
            policy: params.host_key_policy.clone(),
            fingerprint: fingerprint.clone(),
            remote_registry: remote_registry.clone(),
            agent_forwarding: params.agent_forwarding,
            agent_socket: params.agent_socket.clone(),
        };
        let config = Arc::new(client::Config {
            inactivity_timeout: Some(Duration::from_secs(3600)),
            keepalive_interval: if params.keepalive_interval_secs == 0 {
                None
            } else {
                Some(Duration::from_secs(params.keepalive_interval_secs))
            },
            keepalive_max: 3,
            ..Default::default()
        });
        let timeout = Duration::from_secs(params.connect_timeout_secs);
        let mut handle = tokio::time::timeout(
            timeout,
            client::connect(config, (params.host.as_str(), params.port), handler),
        )
        .await
        .map_err(|_| SshError::Timeout)?
        .map_err(|e| {
            // 严格模式下指纹不符时 russh 返回密钥校验类错误；把实际指纹带出来。
            if let HostKeyPolicy::Strict { expected_fingerprint } = &params.host_key_policy {
                let actual = fingerprint
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .unwrap_or_default();
                if !actual.is_empty() {
                    return SshError::HostKeyMismatch {
                        expected: expected_fingerprint.clone(),
                        actual,
                    };
                }
            }
            SshError::Connect(e.to_string())
        })?;

        // 认证链：按 auth_mode 决定尝试顺序；partial success
        // （第一因子通过）后继续其余方式作第二因子。
        let mut effective = params.clone();
        if let Some(cred) = &params.credential {
            effective.apply_credential(cred);
        }
        let params = &effective;
        let mut authed = false;
        let mut partial = false;
        let mut errors: Vec<String> = Vec::new();
        let has_key = params.private_key_path.is_some() || params.private_key_pem.is_some();

        // 尝试顺序（去重）：显式方式优先，Auto/Credential 走全链
        #[derive(Clone, Copy, PartialEq)]
        enum Step { None, Key, Agent, Password, KeyboardInteractive }
        let steps: Vec<Step> = match params.auth_mode {
            SshAuthMode::None => vec![Step::None],
            SshAuthMode::Agent => vec![Step::Agent],
            SshAuthMode::Password => vec![Step::Password, Step::KeyboardInteractive],
            SshAuthMode::Key => vec![Step::Key, Step::KeyboardInteractive, Step::Password],
            SshAuthMode::KeyboardInteractive => {
                vec![Step::Key, Step::KeyboardInteractive, Step::Password, Step::Agent]
            }
            SshAuthMode::Auto | SshAuthMode::Credential => {
                vec![Step::Key, Step::Agent, Step::Password, Step::KeyboardInteractive]
            }
        };

        for step in steps {
            if authed {
                break;
            }
            match step {
                Step::None => match handle.authenticate_none(params.username.clone()).await {
                    Ok(r) if r.success() => authed = true,
                    Ok(_) => errors.push("服务器拒绝无认证登录".into()),
                    Err(e) => errors.push(e.to_string()),
                },
                Step::Key => {
                    if !has_key {
                        continue;
                    }
                    // MFA 模式下私钥只是可选第一因子；Auto/Key/Credential 必试
                    let pass = params.private_key_passphrase.as_deref();
                    let key = match (&params.private_key_path, &params.private_key_pem) {
                        (Some(path), _) => load_secret_key(path, pass)
                            .map_err(|e| SshError::Auth(format!("加载私钥失败: {e}")))?,
                        (_, Some(pem)) => decode_secret_key(pem, pass)
                            .map_err(|e| SshError::Auth(format!("解析私钥失败: {e}")))?,
                        _ => unreachable!("has_key 已保证"),
                    };
                    let hash = handle
                        .best_supported_rsa_hash()
                        .await
                        .map_err(|e| SshError::Auth(e.to_string()))?
                        .flatten();
                    match handle
                        .authenticate_publickey(
                            params.username.clone(),
                            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                        )
                        .await
                    {
                        Ok(r) if r.success() => authed = true,
                        Ok(client::AuthResult::Failure { partial_success: true, .. }) => {
                            partial = true;
                        }
                        Ok(_) => errors.push("公钥认证被拒绝".into()),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                Step::Agent => {
                    // Auto/Credential 仅在显式给 socket 或环境有 SSH_AUTH_SOCK 时试，
                    // 避免无 Agent 环境平白报错拖慢；Agent/MFA 模式必试。
                    let should_try = matches!(
                        params.auth_mode,
                        SshAuthMode::Agent | SshAuthMode::KeyboardInteractive
                    ) || params.agent_socket.is_some()
                        || std::env::var_os("SSH_AUTH_SOCK").is_some();
                    if !should_try {
                        continue;
                    }
                    // MFA 模式且未显式选 Agent：仅作 partial 后的第二因子
                    if params.auth_mode == SshAuthMode::KeyboardInteractive && !partial {
                        continue;
                    }
                    // Agent 认证 future 非 Send，走 spawn_blocking 包装送回 Handle
                    match auth::auth_via_agent_blocking(
                        handle,
                        params.username.clone(),
                        params.agent_socket.clone(),
                    )
                    .await
                    {
                        Ok((returned, Ok(true))) => {
                            handle = returned;
                            authed = true;
                        }
                        Ok((returned, Ok(false))) => {
                            handle = returned;
                            partial = true;
                        }
                        Ok((returned, Err(e))) => {
                            handle = returned;
                            errors.push(e);
                        }
                        Err(e) => {
                            // Handle 已随失败任务丢失，连接无法继续
                            return Err(SshError::Auth(e));
                        }
                    }
                }
                Step::Password => {
                    let Some(password) = &params.password else {
                        continue;
                    };
                    // Key 模式下密码仅作 partial 第二因子
                    if params.auth_mode == SshAuthMode::Key && !partial {
                        continue;
                    }
                    match handle
                        .authenticate_password(params.username.clone(), password.clone())
                        .await
                    {
                        Ok(r) if r.success() => authed = true,
                        Ok(client::AuthResult::Failure { partial_success: true, .. }) => {
                            partial = true;
                        }
                        Ok(_) => errors.push("密码认证被拒绝".into()),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                Step::KeyboardInteractive => {
                    // Password 模式：密码被拒后用 keyboard-interactive 再试
                    // （不少服务器只开 keyboard-interactive 的 PAM 密码）；
                    // Key 模式：仅 partial 后作第二因子；
                    // Auto/Credential：有 MFA 码或已 partial 时试。
                    let should_try = match params.auth_mode {
                        SshAuthMode::KeyboardInteractive | SshAuthMode::Password => true,
                        SshAuthMode::Key => partial,
                        _ => partial || params.mfa_code.is_some(),
                    };
                    if !should_try {
                        continue;
                    }
                    match auth::auth_keyboard_interactive(
                        &mut handle,
                        params.username.clone(),
                        params.password.clone(),
                        params.mfa_code.clone(),
                    )
                    .await
                    {
                        Ok(auth::KiOutcome::Success) => authed = true,
                        Ok(auth::KiOutcome::PartialSuccess) => partial = true,
                        Ok(auth::KiOutcome::Failure) => {
                            errors.push("键盘交互/MFA 认证被拒绝".into())
                        }
                        Err(e) => errors.push(e),
                    }
                }
            }
        }
        if !authed {
            let detail = if errors.is_empty() {
                if partial {
                    "第一因子已通过，但第二因子未完成（检查 MFA 验证码/密码）".to_string()
                } else {
                    "认证被拒绝".to_string()
                }
            } else {
                errors.join("；")
            };
            return Err(SshError::Auth(detail));
        }
        Ok(Self {
            handle: tokio::sync::RwLock::new(handle),
            fingerprint,
            remote_registry,
            agent_forwarding: params.agent_forwarding,
            params_host: params.host.clone(),
        })
    }

    /// 连接是否仍存活（底层会话未关闭；命令层连接缓存复用前探活）。
    pub fn is_alive(&self) -> bool {
        self.handle.try_read().map(|h| !h.is_closed()).unwrap_or(true)
    }

    /// 连接时记录的主机密钥 SHA256 指纹（形如 "SHA256:..."）。
    pub fn host_key_fingerprint(&self) -> Option<String> {
        self.fingerprint.lock().ok().and_then(|g| g.clone())
    }

    pub async fn exec_command(&self, command: &str) -> Result<ExecOutput> {
        if command.trim().is_empty() {
            return Err(SshError::InvalidParams("command 不能为空".into()));
        }
        let mut channel = self
            .handle
            .read()
            .await
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        if self.agent_forwarding {
            let _ = channel.agent_forward(false).await;
        }
        channel
            .exec(true, command)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = None;
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext } => {
                    if ext == 1 {
                        stderr.extend_from_slice(&data);
                    } else {
                        stdout.extend_from_slice(&data);
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                ChannelMsg::Eof | ChannelMsg::Close => {}
                _ => {}
            }
        }
        Ok(ExecOutput {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            exit_code,
        })
    }

    /// 打开带 PTY 的交互 shell 会话。
    pub async fn open_terminal(&self, term: &str, cols: u32, rows: u32) -> Result<TerminalSession> {
        if cols == 0 || rows == 0 {
            return Err(SshError::InvalidParams("cols/rows 不能为 0".into()));
        }
        let channel = self
            .handle
            .read()
            .await
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        channel
            .request_pty(true, if term.is_empty() { "xterm-256color" } else { term }, cols, rows, 0, 0, &[])
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        if self.agent_forwarding {
            let _ = channel.agent_forward(false).await;
        }
        channel
            .request_shell(true)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        let (read_half, write_half) = channel.split();
        Ok(TerminalSession { read_half, write_half: Arc::new(write_half) })
    }
}
