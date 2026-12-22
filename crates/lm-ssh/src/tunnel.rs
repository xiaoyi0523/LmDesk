//! 隧道句柄、流量统计、转发中继与 SOCKS5 协议解析。

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: Option<u64>,
    /// 修改时间（Unix 秒，服务端未返回为 None，界面显示 uid/gid 兜底而非「—」）。
    #[serde(default)]
    pub mtime_unix: Option<u64>,
    /// 权限位（低 12 位，如 0o755）。
    #[serde(default)]
    pub permissions: Option<u32>,
    #[serde(default)]
    pub uid: Option<u32>,
    #[serde(default)]
    pub gid: Option<u32>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
}

/// 本地端口转发的远端目标。
#[derive(Debug, Clone)]
pub(crate) enum ForwardTarget {
    Tcp { host: String, port: u16 },
    Unix { path: String },
}


/// 隧道流量统计快照。
///
/// 方向口径（本地/动态/远程三类一致）：`bytes_up` 为本地侧 -> 远端侧
/// （本地/动态隧道是本地客户端发往 SSH 目标的数据；远程隧道是本地目标
/// 回给远端客户端的数据），`bytes_down` 为远端侧 -> 本地侧。
/// `connections` 为成功建立的转发连接数（通道打开/本地目标连上后才计，
/// SOCKS5 握手失败、通道被拒不计）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelStats {
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub connections: u64,
}

/// 隧道内部原子计数器，转发任务与 TunnelHandle 共享。
#[derive(Debug, Default)]
pub(crate) struct TunnelStatsInner {
    pub(crate) bytes_up: AtomicU64,
    pub(crate) bytes_down: AtomicU64,
    pub(crate) connections: AtomicU64,
}

impl TunnelStatsInner {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub(crate) fn add_up(&self, n: u64) {
        self.bytes_up.fetch_add(n, Ordering::Relaxed);
    }
    pub(crate) fn add_down(&self, n: u64) {
        self.bytes_down.fetch_add(n, Ordering::Relaxed);
    }
    pub(crate) fn inc_connections(&self) {
        self.connections.fetch_add(1, Ordering::Relaxed);
    }
    /// 三个计数器分别原子读取，快照不是跨字段原子的一致视图（统计用途足够）。
    pub(crate) fn snapshot(&self) -> TunnelStats {
        TunnelStats {
            bytes_up: self.bytes_up.load(Ordering::Relaxed),
            bytes_down: self.bytes_down.load(Ordering::Relaxed),
            connections: self.connections.load(Ordering::Relaxed),
        }
    }
}

/// 远程转发注册表的一项：远端监听命中的连接要连到的本地目标。
#[derive(Clone)]
pub(crate) struct RemoteTunnelTarget {
    pub(crate) target_host: String,
    pub(crate) target_port: u16,
    pub(crate) stats: Arc<TunnelStatsInner>,
}

/// (bind_host, bind_port) -> 本地目标。Handler 与 SshConnection 共享同一份。
pub(crate) type RemoteTunnelRegistry = Arc<Mutex<HashMap<(String, u16), RemoteTunnelTarget>>>;

pub(crate) fn lookup_remote_tunnel(
    registry: &RemoteTunnelRegistry,
    connected_address: &str,
    connected_port: u32,
) -> Option<RemoteTunnelTarget> {
    let port = u16::try_from(connected_port).ok()?;
    let map = registry.lock().ok()?;
    if let Some(t) = map.get(&(connected_address.to_string(), port)) {
        return Some(t.clone());
    }
    // 服务器回报的 connected_address 可能与请求 bind_host 写法不同
    // （localhost vs 127.0.0.1、空串 vs 0.0.0.0 等）。同一连接上远端
    // 监听端口唯一，端口唯一命中时按端口兜底；多条同端口不同 host 时
    // 不猜，返回 None 拒绝。
    let mut by_port = map.iter().filter(|((_, p), _)| *p == port);
    match (by_port.next(), by_port.next()) {
        (Some((_, t)), None) => Some(t.clone()),
        _ => None,
    }
}

pub(crate) struct RemoteCleanup {
    pub(crate) conn: Arc<SshConnection>,
    pub(crate) registry: RemoteTunnelRegistry,
    pub(crate) bind_host: String,
    pub(crate) bind_port: u16,
}

/// 一条已启动隧道的句柄。`stop()` 或直接 drop 都会停止隧道：
/// 本地/动态隧道 abort 监听任务（已建立的连接任务不受影响、自然结束）；
/// 远程隧道注销注册表并向服务器发 cancel-tcpip-forward
/// （stop 是同步方法，cancel 在当前 tokio runtime 上 spawn 异步发送，
/// 无 runtime 时只注销本地注册表）。
/// 隧道运行状态（监督任务探活维护，不再以句柄存在等同运行中）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelState { Starting, Running, Degraded, Reconnecting, Failed, Stopped }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelStatus {
    pub state: TunnelState,
    pub stats: TunnelStats,
    pub active_connections: u64,
    pub reconnects: u64,
    pub last_error: Option<String>,
    pub last_probe_unix: u64,
}

#[derive(Debug, Default)]
pub(crate) struct TunnelHealth {
    pub(crate) state: Mutex<TunnelState>,
    pub(crate) active: AtomicU64,
    pub(crate) reconnects: AtomicU64,
    pub(crate) last_error: Mutex<Option<String>>,
    pub(crate) last_probe_unix: AtomicU64,
    pub(crate) stopped: AtomicBool,
}
impl Default for TunnelState { fn default() -> Self { TunnelState::Starting } }
impl TunnelHealth {
    pub(crate) fn new() -> Arc<Self> { Arc::new(Self::default()) }
    pub(crate) fn set(&self, state: TunnelState, error: Option<String>) {
        if let Ok(mut g) = self.state.lock() { *g = state; }
        if error.is_some() {
            if let Ok(mut g) = self.last_error.lock() { *g = error; }
        }
        self.last_probe_unix.store(crate::hostkey::now_unix(), Ordering::Relaxed);
    }
    pub(crate) fn snapshot(&self, stats: TunnelStats) -> TunnelStatus {
        TunnelStatus {
            state: self.state.lock().map(|g| *g).unwrap_or(TunnelState::Failed),
            stats,
            active_connections: self.active.load(Ordering::Relaxed),
            reconnects: self.reconnects.load(Ordering::Relaxed),
            last_error: self.last_error.lock().ok().and_then(|g| g.clone()),
            last_probe_unix: self.last_probe_unix.load(Ordering::Relaxed),
        }
    }
}

/// 指数退避+抖动（毫秒）：base 500ms，上限 30s，抖动由 attempt 派生（可测）。
pub fn tunnel_backoff_ms(attempt: u32) -> u64 {
    let exp = 500u64.saturating_mul(1u64 << attempt.min(6));
    let jitter = (attempt as u64).wrapping_mul(2654435761) % 250;
    exp.min(30_000) + jitter
}

pub struct TunnelHandle {
    pub(crate) stats: Arc<TunnelStatsInner>,
    pub(crate) local_addr: Option<SocketAddr>,
    pub(crate) remote_bind: Option<(String, u16)>,
    pub(crate) task: Option<tokio::task::JoinHandle<()>>,
    pub(crate) remote_cleanup: Option<RemoteCleanup>,
    pub(crate) health: Arc<TunnelHealth>,
}

impl TunnelHandle {
    pub fn stats(&self) -> TunnelStats {
        self.stats.snapshot()
    }
    pub fn status(&self) -> TunnelStatus {
        self.health.snapshot(self.stats.snapshot())
    }
    pub fn is_stopped(&self) -> bool { self.health.stopped.load(Ordering::SeqCst) }
    /// 本地/动态隧道的实际监听地址；远程隧道为 None。
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }
    /// 远程隧道的远端监听 (bind_host, 实际端口)（bind_port 传 0 时为
    /// 服务器分配的端口）；本地/动态隧道为 None。
    pub fn remote_bind(&self) -> Option<(String, u16)> {
        self.remote_bind.clone()
    }
    pub fn stop(mut self) {
        self.shutdown();
    }
    pub(crate) fn shutdown(&mut self) {
        self.health.stopped.store(true, Ordering::SeqCst);
        self.health.set(TunnelState::Stopped, None);
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(cleanup) = self.remote_cleanup.take() {
            if let Ok(mut map) = cleanup.registry.lock() {
                map.remove(&(cleanup.bind_host.clone(), cleanup.bind_port));
            }
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move {
                    let _ = cleanup
                        .conn
                        .handle
                        .read()
                        .await
                        .cancel_tcpip_forward(cleanup.bind_host, cleanup.bind_port as u32)
                        .await;
                });
            }
        }
    }
}

impl Drop for TunnelHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl std::fmt::Debug for TunnelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelHandle")
            .field("stats", &self.stats.snapshot())
            .field("local_addr", &self.local_addr)
            .field("remote_bind", &self.remote_bind)
            .finish_non_exhaustive()
    }
}

/// 本地监听的转发模式：固定目标，或 SOCKS5 动态决定目标。
#[derive(Clone)]
pub(crate) enum ForwardMode {
    Fixed(ForwardTarget),
    Dynamic,
}

/// 本地 socket 与 SSH 通道双向转发并计数。`stream` 恒为本地侧、
/// `channel` 恒为远端侧，故 up/down 口径三类隧道一致（见 TunnelStats）。
/// 支持半关闭：一侧 EOF 后只关对应方向，另一方向继续到 EOF/Close。

/// 本机 Agent socket 与 SSH agent 通道双向转发（半关闭同 relay_tunnel）。
pub(crate) async fn relay_agent_pipe<S>(mut stream: S, mut channel: Channel<client::Msg>)
where S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin {
    let mut buf = vec![0u8; 32 * 1024];
    let mut local_eof = false;
    let mut channel_eof = false;
    loop {
        if local_eof && channel_eof { break; }
        tokio::select! {
            r = stream.read(&mut buf), if !local_eof => match r {
                Ok(0) | Err(_) => { local_eof = true; let _ = channel.eof().await; }
                Ok(n) => { if channel.data(&buf[..n]).await.is_err() { break; } }
            },
            msg = channel.wait(), if !channel_eof => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if stream.write_all(&data).await.is_err() { break; }
                }
                Some(ChannelMsg::Eof) => { channel_eof = true; let _ = stream.shutdown().await; }
                Some(ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
    }
    let _ = channel.close().await;
}

pub(crate) async fn relay_tunnel(
    mut stream: TcpStream,
    mut channel: Channel<client::Msg>,
    stats: Arc<TunnelStatsInner>,
) {
    let mut buf = vec![0u8; 32 * 1024];
    let mut local_eof = false;
    let mut channel_eof = false;
    loop {
        if local_eof && channel_eof {
            break;
        }
        tokio::select! {
            r = stream.read(&mut buf), if !local_eof => match r {
                Ok(0) | Err(_) => {
                    local_eof = true;
                    let _ = channel.eof().await;
                }
                Ok(n) => {
                    if channel.data(&buf[..n]).await.is_err() {
                        break;
                    }
                    stats.add_up(n as u64);
                }
            },
            msg = channel.wait(), if !channel_eof => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if stream.write_all(&data).await.is_err() {
                        break;
                    }
                    stats.add_down(data.len() as u64);
                }
                Some(ChannelMsg::Eof) => {
                    channel_eof = true;
                    let _ = stream.shutdown().await;
                }
                Some(ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
    }
    let _ = channel.close().await;
}

// ---------- SOCKS5（动态隧道）协议解析 ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Socks5Error {
    UnsupportedVersion(u8),
    NoAcceptableMethods,
    UnsupportedCommand(u8),
    UnsupportedAddressType(u8),
    Malformed(&'static str),
}

impl Socks5Error {
    /// SOCKS5 请求失败回复码（RFC 1928 REP 字段）。
    pub(crate) fn reply_code(&self) -> u8 {
        match self {
            Socks5Error::UnsupportedCommand(_) => 0x07, // Command not supported
            Socks5Error::UnsupportedAddressType(_) => 0x08, // Address type not supported
            _ => 0x01,                                  // General failure
        }
    }
}

/// 解析客户端问候 `VER | NMETHODS | METHODS...`，要求版本 5 且提供无认证（0x00）。
pub(crate) fn parse_socks5_greeting(buf: &[u8]) -> std::result::Result<(), Socks5Error> {
    if buf.len() < 2 {
        return Err(Socks5Error::Malformed("问候太短"));
    }
    if buf[0] != 0x05 {
        return Err(Socks5Error::UnsupportedVersion(buf[0]));
    }
    let n = buf[1] as usize;
    if buf.len() < 2 + n {
        return Err(Socks5Error::Malformed("问候方法列表不完整"));
    }
    if !buf[2..2 + n].contains(&0x00) {
        return Err(Socks5Error::NoAcceptableMethods);
    }
    Ok(())
}

/// 解析 CONNECT 请求 `VER | CMD | RSV | ATYP | DST.ADDR | DST.PORT`，
/// 返回 (目标主机字符串, 端口)。域名原样返回，交给 direct-tcpip 在远端解析。
pub(crate) fn parse_socks5_request(buf: &[u8]) -> std::result::Result<(String, u16), Socks5Error> {
    if buf.len() < 4 {
        return Err(Socks5Error::Malformed("请求太短"));
    }
    if buf[0] != 0x05 {
        return Err(Socks5Error::UnsupportedVersion(buf[0]));
    }
    if buf[1] != 0x01 {
        return Err(Socks5Error::UnsupportedCommand(buf[1]));
    }
    let port_at = |i: usize| u16::from_be_bytes([buf[i], buf[i + 1]]);
    match buf[3] {
        0x01 => {
            if buf.len() < 10 {
                return Err(Socks5Error::Malformed("IPv4 请求不完整"));
            }
            let ip = Ipv4Addr::new(buf[4], buf[5], buf[6], buf[7]);
            Ok((ip.to_string(), port_at(8)))
        }
        0x03 => {
            if buf.len() < 5 {
                return Err(Socks5Error::Malformed("域名请求不完整"));
            }
            let len = buf[4] as usize;
            if len == 0 {
                return Err(Socks5Error::Malformed("域名为空"));
            }
            if buf.len() < 5 + len + 2 {
                return Err(Socks5Error::Malformed("域名请求不完整"));
            }
            let host = std::str::from_utf8(&buf[5..5 + len])
                .map_err(|_| Socks5Error::Malformed("域名不是 UTF-8"))?;
            Ok((host.to_string(), port_at(5 + len)))
        }
        0x04 => {
            if buf.len() < 22 {
                return Err(Socks5Error::Malformed("IPv6 请求不完整"));
            }
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&buf[4..20]);
            Ok((Ipv6Addr::from(octets).to_string(), port_at(20)))
        }
        other => Err(Socks5Error::UnsupportedAddressType(other)),
    }
}

/// SOCKS5 回复 `VER | REP | RSV | ATYP=IPv4 | BND.ADDR=0.0.0.0 | BND.PORT=0`。
pub(crate) fn socks5_reply(code: u8) -> [u8; 10] {
    [0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0]
}

/// 完成 SOCKS5 无认证握手并读出 CONNECT 目标；失败时已按协议回复
/// （或静默关连接）并返回 None。成功回复要等通道打开后由调用方发，
/// 这样通道被拒时能回复 0x05 而不是先报成功。
/// 全程 read_exact 精确读长，不用缓冲读，避免吞掉握手后的载荷字节。
pub(crate) async fn socks5_read_target(stream: &mut TcpStream) -> Option<(String, u16)> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await.ok()?;
    let mut greeting = vec![head[0], head[1]];
    greeting.resize(2 + head[1] as usize, 0);
    stream.read_exact(&mut greeting[2..]).await.ok()?;
    match parse_socks5_greeting(&greeting) {
        Ok(()) => {
            stream.write_all(&[0x05, 0x00]).await.ok()?;
        }
        Err(Socks5Error::NoAcceptableMethods) => {
            let _ = stream.write_all(&[0x05, 0xFF]).await;
            return None;
        }
        Err(_) => return None,
    }

    let mut req_head = [0u8; 4];
    stream.read_exact(&mut req_head).await.ok()?;
    if req_head[0] != 0x05 {
        return None;
    }
    if req_head[1] != 0x01 {
        let _ = stream
            .write_all(&socks5_reply(Socks5Error::UnsupportedCommand(req_head[1]).reply_code()))
            .await;
        return None;
    }
    // 按地址类型确定还要读多少字节（地址 + 2 字节端口）。
    let mut request = req_head.to_vec();
    match req_head[3] {
        0x01 => {
            request.resize(10, 0);
            stream.read_exact(&mut request[4..]).await.ok()?;
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await.ok()?;
            request.push(len[0]);
            let end = request.len() + len[0] as usize + 2;
            request.resize(end, 0);
            let start = 5;
            stream.read_exact(&mut request[start..]).await.ok()?;
        }
        0x04 => {
            request.resize(22, 0);
            stream.read_exact(&mut request[4..]).await.ok()?;
        }
        other => {
            let _ = stream
                .write_all(&socks5_reply(Socks5Error::UnsupportedAddressType(other).reply_code()))
                .await;
            return None;
        }
    }
    match parse_socks5_request(&request) {
        Ok(target) => Some(target),
        Err(e) => {
            let _ = stream.write_all(&socks5_reply(e.reply_code())).await;
            None
        }
    }
}
