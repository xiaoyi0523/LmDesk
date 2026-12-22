//! SshConnection 的端口转发方法（本地/远程/动态）。

use super::*;

impl SshConnection {
    /// 本地端口转发：监听 local_addr，每个连接经 direct-tcpip 转到 remote_host:remote_port。
    /// 返回监听的实际地址与后台任务句柄（abort 即停止转发）。
    pub async fn local_forward(
        self: Arc<Self>,
        local_addr: &str,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
        if remote_host.trim().is_empty() || remote_port == 0 {
            return Err(SshError::InvalidParams("remote_host/remote_port 无效".into()));
        }
        let listener = TcpListener::bind(local_addr).await?;
        Ok(self.spawn_forward(
            listener,
            ForwardMode::Fixed(ForwardTarget::Tcp {
                host: remote_host.to_string(),
                port: remote_port,
            }),
            TunnelStatsInner::new(),
            TunnelHealth::new(),
        ))
    }

    /// 本地端口转发到远端 Unix socket：监听 local_addr，每个连接经
    /// direct-streamlocal@openssh.com 通道转到远端 `socket_path`
    /// （如 /var/run/docker.sock）。需要 sshd 开启 AllowStreamLocalForwarding
    /// （OpenSSH 默认开启）；服务器不支持时通道打开失败、连接被关，
    /// 上层协议（如 Docker ping）会真实报错。
    /// 返回监听的实际地址与后台任务句柄（abort 即停止转发）。
    pub async fn local_forward_unix(
        self: Arc<Self>,
        local_addr: &str,
        socket_path: &str,
    ) -> Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
        if !socket_path.starts_with('/') {
            return Err(SshError::InvalidParams(format!(
                "远端 socket 路径必须是绝对路径: {socket_path}"
            )));
        }
        let listener = TcpListener::bind(local_addr).await?;
        Ok(self.spawn_forward(
            listener,
            ForwardMode::Fixed(ForwardTarget::Unix { path: socket_path.to_string() }),
            TunnelStatsInner::new(),
            TunnelHealth::new(),
        ))
    }

    /// 本地隧道（带流量统计）：监听 bind_addr（如 "127.0.0.1:8080"，
    /// 端口 0 表示系统分配，实际地址见 TunnelHandle::local_addr），
    /// 每个连接经 direct-tcpip 转到 target_host:target_port。
    pub async fn start_local_tunnel(
        self: Arc<Self>,
        bind_addr: &str,
        target_host: &str,
        target_port: u16,
    ) -> Result<TunnelHandle> {
        if target_host.trim().is_empty() || target_port == 0 {
            return Err(SshError::InvalidParams("target_host/target_port 无效".into()));
        }
        let listener = TcpListener::bind(bind_addr).await?;
        let stats = TunnelStatsInner::new();
        let health = TunnelHealth::new();
        let (addr, task) = self.spawn_forward(
            listener,
            ForwardMode::Fixed(ForwardTarget::Tcp {
                host: target_host.to_string(),
                port: target_port,
            }),
            stats.clone(),
            health.clone(),
        );
        health.set(TunnelState::Running, None);
        Ok(TunnelHandle {
            stats,
            local_addr: Some(addr),
            remote_bind: None,
            task: Some(task),
            remote_cleanup: None,
            health,
        })
    }

    /// 动态隧道：本地起 SOCKS5 服务（无认证、仅 CONNECT、支持
    /// IPv4/域名/IPv6 目标），每个连接按 SOCKS5 请求的目标经
    /// direct-tcpip 转发，域名在远端解析。实际监听地址见
    /// TunnelHandle::local_addr。
    pub async fn start_dynamic_tunnel(
        self: Arc<Self>,
        bind_addr: &str,
    ) -> Result<TunnelHandle> {
        let listener = TcpListener::bind(bind_addr).await?;
        let stats = TunnelStatsInner::new();
        let health = TunnelHealth::new();
        let (addr, task) = self.spawn_forward(listener, ForwardMode::Dynamic, stats.clone(), health.clone());
        health.set(TunnelState::Running, None);
        Ok(TunnelHandle {
            stats,
            local_addr: Some(addr),
            remote_bind: None,
            task: Some(task),
            remote_cleanup: None,
            health,
        })
    }

    /// 远程隧道：请求服务器在 bind_host:bind_port 监听（bind_port 为 0
    /// 时由服务器分配，实际端口见 TunnelHandle::remote_bind），远端连入
    /// 的连接经 forwarded-tcpip 通道回来，再连本地 target_host:target_port。
    /// 需要 sshd 允许远程转发（AllowTcpForwarding，默认开启）；bind_host
    /// 非回环地址还需 GatewayPorts。服务器拒绝时返回 Err。
    /// 同一连接上 (bind_host, bind_port) 不能重复注册。
    pub async fn start_remote_tunnel(
        self: Arc<Self>,
        bind_host: &str,
        bind_port: u16,
        target_host: &str,
        target_port: u16,
    ) -> Result<TunnelHandle> {
        if bind_host.contains(char::is_whitespace) {
            return Err(SshError::InvalidParams("bind_host 不能含空白".into()));
        }
        if target_host.trim().is_empty() || target_port == 0 {
            return Err(SshError::InvalidParams("target_host/target_port 无效".into()));
        }
        fn register(
            registry: &Mutex<HashMap<(String, u16), RemoteTunnelTarget>>,
            bind_host: &str,
            bind_port: u16,
            target: RemoteTunnelTarget,
        ) -> Result<()> {
            let mut map = registry
                .lock()
                .map_err(|_| SshError::Channel("远程转发注册表锁中毒".into()))?;
            let key = (bind_host.to_string(), bind_port);
            if map.contains_key(&key) {
                return Err(SshError::InvalidParams(format!(
                    "远程转发 {bind_host}:{bind_port} 已存在"
                )));
            }
            map.insert(key, target);
            Ok(())
        }
        fn unregister(
            registry: &Mutex<HashMap<(String, u16), RemoteTunnelTarget>>,
            bind_host: &str,
            bind_port: u16,
        ) {
            if let Ok(mut map) = registry.lock() {
                map.remove(&(bind_host.to_string(), bind_port));
            }
        }
        let stats = TunnelStatsInner::new();
        let target = RemoteTunnelTarget {
            target_host: target_host.to_string(),
            target_port,
            stats: stats.clone(),
        };
        // bind_port 已知时先注册再请求，避免服务器刚监听就有连接进来时
        // 注册表还没这条而被拒；请求失败则注销。
        if bind_port != 0 {
            // 独立函数里持锁，避免 MutexGuard 进入 async future 状态（!Send）
            register(&self.remote_registry, bind_host, bind_port, target.clone())?;
        }
        // tcpip_forward 需要 &mut Handle：写锁独占。等待服务器回复期间
        // 其他开通道操作会排队，回复由会话任务处理、不依赖这把锁，不会死锁。
        let requested = {
            let mut handle = self.handle.write().await;
            handle.tcpip_forward(bind_host.to_string(), bind_port as u32).await
        };
        let allocated = match requested {
            Ok(port) => port,
            Err(e) => {
                if bind_port != 0 {
                    unregister(&self.remote_registry, bind_host, bind_port);
                }
                return Err(SshError::Channel(format!("远程转发请求被拒绝: {e}")));
            }
        };
        // port 传 0 时返回值是服务器分配的端口；传具体端口时返回 0。
        let effective_port = if bind_port == 0 {
            match u16::try_from(allocated) {
                Ok(p) if p != 0 => p,
                _ => {
                    return Err(SshError::Channel(format!(
                        "服务器返回的远程转发端口无效: {allocated}"
                    )))
                }
            }
        } else {
            bind_port
        };
        if bind_port == 0 {
            // 分配端口事先未知，只能请求成功后注册（此后才有人知道端口可连）。
            if let Err(e) = register(&self.remote_registry, bind_host, effective_port, target) {
                let _ = self
                    .handle
                    .read()
                    .await
                    .cancel_tcpip_forward(bind_host.to_string(), effective_port as u32)
                    .await;
                return Err(e);
            }
        }
        let health = TunnelHealth::new();
        health.set(TunnelState::Running, None);
        Ok(TunnelHandle {
            stats,
            local_addr: None,
            remote_bind: Some((bind_host.to_string(), effective_port)),
            task: None,
            health,
            remote_cleanup: Some(RemoteCleanup {
                conn: self.clone(),
                registry: self.remote_registry.clone(),
                bind_host: bind_host.to_string(),
                bind_port: effective_port,
            }),
        })
    }

    fn spawn_forward(
        self: Arc<Self>,
        listener: TcpListener,
        mode: ForwardMode,
        stats: Arc<TunnelStatsInner>,
        health: Arc<TunnelHealth>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let addr = listener.local_addr().expect("已绑定的 listener 必有本地地址");
        // 探活任务：SSH 会话关闭即降级（命令层监督据此重连整条隧道）
        {
            let conn = self.clone();
            let health = health.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    if health.stopped.load(Ordering::SeqCst) { break; }
                    if conn.is_alive() {
                        if matches!(health.snapshot(TunnelStats::default()).state,
                            TunnelState::Degraded | TunnelState::Starting) {
                            health.set(TunnelState::Running, None);
                        } else {
                            health.last_probe_unix.store(crate::hostkey::now_unix(), Ordering::Relaxed);
                        }
                    } else {
                        health.set(TunnelState::Degraded,
                            Some("SSH 会话已断开，等待监督重连".into()));
                    }
                }
            });
        }
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, peer) = match listener.accept().await {
                    Ok(v) => v,
                    Err(e) => {
                        if !health.stopped.load(Ordering::SeqCst) {
                            health.set(TunnelState::Failed, Some(format!("本地监听 accept 失败: {e}")));
                        }
                        break;
                    }
                };
                let conn = self.clone();
                let mode = mode.clone();
                let stats = stats.clone();
                let health = health.clone();
                tokio::spawn(async move {
                    let channel = match &mode {
                        ForwardMode::Fixed(ForwardTarget::Tcp { host, port }) => conn
                            .handle
                            .read()
                            .await
                            .channel_open_direct_tcpip(
                                host.clone(),
                                *port as u32,
                                peer.ip().to_string(),
                                peer.port() as u32,
                            )
                            .await
                            .ok(),
                        ForwardMode::Fixed(ForwardTarget::Unix { path }) => conn
                            .handle
                            .read()
                            .await
                            .channel_open_direct_streamlocal(path.clone())
                            .await
                            .ok(),
                        ForwardMode::Dynamic => {
                            // 握手限时，防半开连接长期占任务。
                            let target = tokio::time::timeout(
                                Duration::from_secs(30),
                                socks5_read_target(&mut stream),
                            )
                            .await
                            .ok()
                            .flatten();
                            let Some((host, port)) = target else { return };
                            match conn
                                .handle
                                .read()
                                .await
                                .channel_open_direct_tcpip(
                                    host,
                                    port as u32,
                                    peer.ip().to_string(),
                                    peer.port() as u32,
                                )
                                .await
                            {
                                Ok(channel) => {
                                    if stream.write_all(&socks5_reply(0x00)).await.is_err() {
                                        let _ = channel.close().await;
                                        return;
                                    }
                                    Some(channel)
                                }
                                Err(_) => {
                                    // 0x05 Connection refused
                                    let _ = stream.write_all(&socks5_reply(0x05)).await;
                                    return;
                                }
                            }
                        }
                    };
                    let Some(channel) = channel else {
                        health.set(TunnelState::Degraded,
                            Some("转发通道打开失败（目标不可达或 SSH 已断）".into()));
                        return;
                    };
                    health.set(TunnelState::Running, None);
                    stats.inc_connections();
                    health.active.fetch_add(1, Ordering::Relaxed);
                    relay_tunnel(stream, channel, stats).await;
                    health.active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        (addr, task)
    }

    /// 服务器监控采集：一条组合命令取 load/mem/disk/cpu 核数，本地解析。
    pub async fn collect_metrics(&self) -> Result<ServerMetrics> {
        let out = self.exec_command(METRICS_COMMAND).await?;
        if out.exit_code.unwrap_or(1) != 0 && out.stdout.trim().is_empty() {
            return Err(SshError::Channel(format!(
                "监控采集命令失败: {}",
                out.stderr.trim()
            )));
        }
        parse_metrics(&out.stdout)
    }

    /// 打开 exec 通道（双向），供 SCP 等基于 exec 的协议复用。
    pub async fn open_exec_channel(&self, command: &str) -> Result<ExecChannel> {
        if command.trim().is_empty() {
            return Err(SshError::InvalidParams("command 不能为空".into()));
        }
        let channel = self
            .handle
            .read()
            .await
            .channel_open_session()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))?;
        Ok(ExecChannel { channel })
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.handle
            .read()
            .await
            .disconnect(Disconnect::ByApplication, "", "en")
            .await
            .map_err(|e| SshError::Connect(e.to_string()))
    }
}
