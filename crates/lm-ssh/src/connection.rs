//! SshConnection：连接、exec、打开终端。

use super::*;

/// 已认证的 SSH 连接。内部 Handle 可并发开多个 channel。
/// Handle 用 RwLock 包裹：绝大多数方法是 &self（读锁并发），只有
/// tcpip_forward 需要 &mut（写锁独占，远程隧道启动时短暂持有）。
pub struct SshConnection {
    pub(crate) handle: tokio::sync::RwLock<Handle<Handler>>,
    pub(crate) fingerprint: Arc<Mutex<Option<String>>>,
    pub(crate) host_key_info: Arc<Mutex<Option<(String, Option<String>)>>>,
    /// 跳板机链连接（保活：任一跳断开整链失效）。
    pub(crate) _jumps: Vec<Arc<SshConnection>>,
    pub(crate) remote_registry: RemoteTunnelRegistry,
    pub(crate) agent_forwarding: bool,
    pub params_host: String,
}

/// 流式 exec 结果（P05）：stdout 逐 chunk 交回调聚合，不全量驻内存；
/// stderr 只保留前 64KiB。
#[derive(Debug, Clone, Default)]
pub struct ExecStreamOutcome {
    pub stderr: String,
    pub exit_code: Option<u32>,
    pub stdout_bytes: u64,
    /// stdout 超过总上限被截停时为 true（channel 已关闭）。
    pub truncated: bool,
}

impl SshConnection {
    /// 认证前探测主机密钥：以 RejectAll 完成密钥交换后立即断开，
    /// 不发送密码/私钥签名。跳板机链逐跳探测（每跳都须先过信任判定，
    /// 命令层据此弹窗；任一跳未知/变更时错误定位到该跳）。
    pub async fn probe_host_key(params: &SshParams) -> Result<HostKeyInfo> {
        params.validate()?;
        // 先逐跳探测跳板机本身（直连部分），再经链探测目标
        let mut chain: Vec<Arc<SshConnection>> = Vec::new();
        for (i, jump) in params.jump_hosts.iter().enumerate() {
            let info = Self::probe_one(jump, chain.last()).await.map_err(|e| {
                SshError::Connect(format!("第 {} 跳跳板机 {}:{} 主机密钥探测失败: {e}", i + 1, jump.host, jump.port))
            })?;
            // 探测通过后按该跳自身策略正式连接，作为下一跳通道
            let _ = info;
            let conn = Self::connect_one(jump, chain.last()).await.map_err(|e| {
                SshError::Connect(format!("第 {} 跳跳板机 {}:{} 连接失败: {e}", i + 1, jump.host, jump.port))
            })?;
            chain.push(Arc::new(conn));
        }
        Self::probe_one(params, chain.last()).await
    }

    async fn probe_one(params: &SshParams, via: Option<&Arc<SshConnection>>) -> Result<HostKeyInfo> {
        let mut probe = params.clone();
        probe.host_key_policy = HostKeyPolicy::RejectAll;
        probe.jump_hosts = Vec::new();
        let slot: Arc<Mutex<Option<HostKeyInfo>>> = Arc::new(Mutex::new(None));
        match Self::connect_inner_probe(&probe, via, Some(slot.clone())).await {
            Ok(_) => Err(SshError::Connect("主机密钥探测异常：RejectAll 仍连接成功".into())),
            Err(e) => {
                let info = slot.lock().ok().and_then(|g| g.clone());
                match info {
                    Some(info) => Ok(info),
                    None => Err(e),
                }
            }
        }
    }

    pub async fn connect(params: &SshParams) -> Result<Self> {
        params.validate()?;
        if params.jump_hosts.is_empty() {
            return Self::connect_inner_probe(params, None, None).await;
        }
        let mut chain: Vec<Arc<SshConnection>> = Vec::new();
        for (i, jump) in params.jump_hosts.iter().enumerate() {
            let conn = Self::connect_inner_probe(jump, chain.last(), None).await.map_err(|e| match e {
                // 主机密钥结构化错误原样透传（info 里含该跳 host/port，前端定位到跳）
                SshError::HostKeyUnknown(_) | SshError::HostKeyChanged(_) => e,
                other => SshError::Connect(format!(
                    "第 {} 跳跳板机 {}:{} 连接失败: {other}", i + 1, jump.host, jump.port)),
            })?;
            chain.push(Arc::new(conn));
        }
        let mut target = params.clone();
        target.jump_hosts = Vec::new();
        let mut conn = Self::connect_inner_probe(&target, chain.last(), None).await?;
        conn._jumps = chain;
        Ok(conn)
    }

    async fn connect_one(params: &SshParams, via: Option<&Arc<SshConnection>>) -> Result<Self> {
        Self::connect_inner_probe(params, via, None).await
    }

    async fn connect_inner_probe(
        params: &SshParams,
        via: Option<&Arc<SshConnection>>,
        probe_slot: Option<Arc<Mutex<Option<HostKeyInfo>>>>,
    ) -> Result<Self> {
        let fingerprint = Arc::new(Mutex::new(None));
        let host_key_info = Arc::new(Mutex::new(None));
        let remote_registry: RemoteTunnelRegistry = Arc::new(Mutex::new(HashMap::new()));
        let handler = Handler {
            policy: params.host_key_policy.clone(),
            fingerprint: fingerprint.clone(),
            host_key_info: host_key_info.clone(),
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
        let connect_fut = async {
            match via {
                Some(via) => {
                    let channel = via.handle.read().await
                        .channel_open_direct_tcpip(
                            params.host.clone(), params.port as u32,
                            "127.0.0.1".to_string(), 0,
                        )
                        .await
                        .map_err(|e| russh::Error::from(std::io::Error::new(
                            std::io::ErrorKind::ConnectionRefused,
                            format!("跳板机 direct-tcpip 通道被拒: {e}"))))?;
                    client::connect_stream(config, channel.into_stream(), handler).await
                }
                None => client::connect(config, (params.host.as_str(), params.port), handler).await,
            }
        };
        let mut handle = tokio::time::timeout(timeout, connect_fut)
        .await
        .map_err(|_| SshError::Timeout)?
        .map_err(|e| {
            if let Some(slot) = &probe_slot {
                let fp = fingerprint.lock().ok().and_then(|g| g.clone());
                if let Some(fp) = fp {
                    let (algorithm, key_openssh) = host_key_info.lock().ok()
                        .and_then(|g| g.clone()).unwrap_or_default();
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(HostKeyInfo {
                            host: params.host.clone(), port: params.port,
                            algorithm, fingerprint: fp, key_openssh,
                        });
                    }
                }
            }
            // 主机密钥门禁：指纹已捕获且策略非放行时，返回结构化错误
            // （认证尚未发生，密码/私钥签名未发送），命令层据此弹窗确认。
            let actual = fingerprint.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
            if !actual.is_empty() {
                let (algorithm, key_openssh) = host_key_info.lock().ok()
                    .and_then(|g| g.clone()).unwrap_or_default();
                let info = HostKeyInfo {
                    host: params.host.clone(), port: params.port,
                    algorithm, fingerprint: actual.clone(), key_openssh,
                };
                match &params.host_key_policy {
                    HostKeyPolicy::RejectAll => {
                        return SshError::HostKeyUnknown(
                            serde_json::to_string(&info).unwrap_or_default());
                    }
                    HostKeyPolicy::Strict { expected_fingerprint }
                        if actual.trim_start_matches("SHA256:")
                            != expected_fingerprint.trim().trim_start_matches("SHA256:") =>
                    {
                        let payload = serde_json::json!({
                            "info": info, "expected_fingerprint": expected_fingerprint,
                        });
                        return SshError::HostKeyChanged(payload.to_string());
                    }
                    _ => {}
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
            host_key_info,
            _jumps: Vec::new(),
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
    /// 本次连接的主机密钥完整信息（算法/指纹/OpenSSH 形式）。
    pub fn host_key_info(&self, host: &str, port: u16) -> Option<HostKeyInfo> {
        let fingerprint = self.host_key_fingerprint()?;
        let (algorithm, key_openssh) = self.host_key_info.lock().ok()
            .and_then(|g| g.clone()).unwrap_or_default();
        Some(HostKeyInfo { host: host.to_string(), port, algorithm, fingerprint, key_openssh })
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
            channel.agent_forward(true).await.map_err(|e| SshError::Channel(
                format!("Agent 转发请求被服务器拒绝（检查 sshd AllowAgentForwarding）: {e}")))?;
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

    /// 流式执行（P05）：stdout 逐 chunk 回调（调用方逐行解析聚合），
    /// 总输出超过 max_stdout_bytes 立即关 channel 停拉并标 truncated；
    /// stderr 封顶 64KiB。回调返回 Err 时同样关 channel 并上抛。
    pub async fn exec_command_streaming<F>(
        &self,
        command: &str,
        max_stdout_bytes: u64,
        mut on_stdout: F,
    ) -> Result<ExecStreamOutcome>
    where
        F: FnMut(&[u8]) -> std::result::Result<(), String>,
    {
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
            channel.agent_forward(true).await.map_err(|e| SshError::Channel(
                format!("Agent 转发请求被服务器拒绝（检查 sshd AllowAgentForwarding）: {e}")))?;
        }
        channel
            .exec(true, command)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        const STDERR_CAP: usize = 64 * 1024;
        let mut stderr: Vec<u8> = Vec::new();
        let mut exit_code = None;
        let mut stdout_bytes = 0u64;
        let mut truncated = false;
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    stdout_bytes += data.len() as u64;
                    if stdout_bytes > max_stdout_bytes {
                        truncated = true;
                        let _ = channel.close().await;
                        break;
                    }
                    if let Err(e) = on_stdout(&data) {
                        let _ = channel.close().await;
                        return Err(SshError::Channel(e));
                    }
                }
                ChannelMsg::ExtendedData { data, ext } => {
                    if ext == 1 {
                        if stderr.len() < STDERR_CAP {
                            let take = (STDERR_CAP - stderr.len()).min(data.len());
                            stderr.extend_from_slice(&data[..take]);
                        }
                    } else {
                        stdout_bytes += data.len() as u64;
                        if stdout_bytes > max_stdout_bytes {
                            truncated = true;
                            let _ = channel.close().await;
                            break;
                        }
                        if let Err(e) = on_stdout(&data) {
                            let _ = channel.close().await;
                            return Err(SshError::Channel(e));
                        }
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                ChannelMsg::Eof | ChannelMsg::Close => {}
                _ => {}
            }
        }
        Ok(ExecStreamOutcome {
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            exit_code,
            stdout_bytes,
            truncated,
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
            channel.agent_forward(true).await.map_err(|e| SshError::Channel(
                format!("Agent 转发请求被服务器拒绝（检查 sshd AllowAgentForwarding）: {e}")))?;
        }
        channel
            .request_shell(true)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        let (read_half, write_half) = channel.split();
        Ok(TerminalSession { read_half, write_half: Arc::new(write_half) })
    }
}
