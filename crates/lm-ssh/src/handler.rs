//! russh 客户端 Handler（主机密钥校验/远程转发/Agent 转发）。

use super::*;

pub(crate) struct Handler {
    pub(crate) policy: HostKeyPolicy,
    pub(crate) fingerprint: Arc<Mutex<Option<String>>>,
    /// (算法, "algo base64")，主机密钥信任库记录/导出用。
    pub(crate) host_key_info: Arc<Mutex<Option<(String, Option<String>)>>>,
    /// 远程转发注册表，与 SshConnection 共享同一份。
    pub(crate) remote_registry: RemoteTunnelRegistry,
    /// Agent 转发开关 + 本机 Agent socket（None 用 SSH_AUTH_SOCK）。
    pub(crate) agent_forwarding: bool,
    pub(crate) agent_socket: Option<String>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        let fp = server_public_key.fingerprint(HashAlg::Sha256).to_string();
        if let Ok(mut slot) = self.fingerprint.lock() {
            *slot = Some(fp.clone());
        }
        if let Ok(mut slot) = self.host_key_info.lock() {
            *slot = Some((
                server_public_key.algorithm().to_string(),
                server_public_key.to_openssh().ok(),
            ));
        }
        Ok(match &self.policy {
            HostKeyPolicy::AcceptAndRecord => true,
            HostKeyPolicy::Strict { expected_fingerprint } => {
                fp == expected_fingerprint.trim()
                    || fp.trim_start_matches("SHA256:")
                        == expected_fingerprint.trim().trim_start_matches("SHA256:")
            }
            HostKeyPolicy::RejectAll => false,
        })
    }

    /// 远端监听收到连接时服务器开 forwarded-tcpip 通道进来：
    /// 按 (connected_address, connected_port) 查注册表，连本地目标双向转发。
    /// 回调运行在会话任务里，必须 spawn 出去，不能在这里 await 转发，
    /// 否则整个 SSH 会话被一条连接堵住。
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<client::Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let target = lookup_remote_tunnel(&self.remote_registry, connected_address, connected_port);
        tokio::spawn(async move {
            let Some(target) = target else {
                // 没有对应注册（已 stop 或非本连接请求的转发）：直接关通道拒绝。
                let _ = channel.close().await;
                return;
            };
            match TcpStream::connect((target.target_host.as_str(), target.target_port)).await {
                Ok(stream) => {
                    target.stats.inc_connections();
                    relay_tunnel(stream, channel, target.stats).await;
                }
                Err(_) => {
                    let _ = channel.close().await;
                }
            }
        });
        Ok(())
    }

    /// 服务器开 auth-agent 转发通道：桥接到本机 Agent socket 双向转发。
    /// 未开启转发时直接关通道拒绝。回调里 spawn，不能 await 转发本身。
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<client::Msg>,
        _session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        if !self.agent_forwarding {
            let _ = channel.close().await;
            return Ok(());
        }
        let socket = self.agent_socket.clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty()));
        tokio::spawn(async move {
            #[cfg(unix)]
            {
                let Some(socket) = socket else {
                    let _ = channel.close().await;
                    return;
                };
                match tokio::net::UnixStream::connect(&socket).await {
                    Ok(stream) => relay_agent_pipe(stream, channel).await,
                    Err(_) => { let _ = channel.close().await; }
                }
            }
            #[cfg(not(unix))]
            {
                // Windows：桥接到 OpenSSH Agent 命名管道（或配置的管道路径）
                let pipe = socket.unwrap_or_else(|| r"\\.\pipe\openssh-ssh-agent".to_string());
                match tokio::net::windows::named_pipe::ClientOptions::new().open(&pipe) {
                    Ok(stream) => relay_agent_pipe(stream, channel).await,
                    Err(e) => {
                        eprintln!("[LmDesk] Agent 转发失败：无法打开 Agent 管道 {pipe}: {e}");
                        let _ = channel.close().await;
                    }
                }
            }
        });
        Ok(())
    }
}
