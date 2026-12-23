//! 测试专用进程内 SSH 服务器（russh server + russh-sftp server）：
//! exec/shell 真跑本机 `sh`（cwd=配置 root），SFTP 落 root 目录，
//! direct-tcpip/streamlocal/远程转发真转发，认证支持
//! none/密码/公钥/keyboard-interactive/partial。仅 cfg(test) 编译，
//! lm-transfer 的集成测试以 #[path] 复用同一份实现。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rand_core::OsRng;
use russh::keys::{Algorithm, HashAlg, PrivateKey};
use russh::server::Server as _;
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, CryptoVec};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Default)]
pub struct MockConfig {
    /// exec cwd 与 SFTP 根目录。
    pub root: PathBuf,
    pub password: Option<String>,
    pub accept_none: bool,
    /// 接受的公钥 SHA256 指纹（None 且 accept_any_key=false 时拒绝公钥）。
    pub publickey_fingerprint: Option<String>,
    pub accept_any_key: bool,
    /// keyboard-interactive 轮次：每轮 (prompts, 期望应答)。
    pub ki_rounds: Vec<(Vec<(String, bool)>, Vec<String>)>,
    /// 密码正确时先回 partial_success（逼第二因子）。
    pub partial_password: bool,
    /// 公钥正确时先回 partial_success。
    pub partial_publickey: bool,
    pub reject_pty: bool,
    pub reject_shell: bool,
    pub reject_exec: bool,
    pub reject_subsystem: bool,
    pub reject_direct_tcpip: bool,
    pub reject_streamlocal: bool,
    pub reject_tcpip_forward: bool,
    pub reject_agent_request: bool,
    /// exec 命令子串 -> (stdout, stderr, exit_code) 罐头回复（优先于 sh）。
    pub exec_overrides: Vec<(String, String, String, u32)>,
    /// exec/shell 时主动开 auth-agent 通道发 "agent-ping" 并记录回读。
    pub open_agent_channel: bool,
    /// tcpip_forward 成功后立刻开一条未注册端口的 forwarded 通道。
    pub open_unregistered_forward: bool,
    /// forwarded 通道 connected_address 回报值覆盖（测注册表端口兜底）。
    pub forward_report_addr: Option<String>,
    /// SFTP: fstat/stat 不报 size（测 total 未知分支）。
    pub sftp_omit_size: bool,
    /// SFTP: write 只 ack 不落盘（测上传校验失败）。
    pub sftp_drop_writes: bool,
    /// SFTP: readdir 注入非法名条目。
    pub sftp_illegal_name: bool,
    /// SFTP: stat size 覆盖（测下载校验失败）。
    pub sftp_size_override: Option<u64>,
}

#[derive(Default)]
pub struct MockState {
    pub auth_log: Vec<String>,
    pub exec_log: Vec<String>,
    pub agent_reply: Vec<u8>,
    pub agent_channel_error: Option<String>,
    pub forwarded_opened: usize,
    pub pty_sizes: Vec<(u32, u32)>,
    pub window_changes: Vec<(u32, u32)>,
}

pub struct MockSsh {
    pub addr: std::net::SocketAddr,
    pub host_fingerprint: String,
    pub state: Arc<Mutex<MockState>>,
    shutdown: server::RunningServerHandle,
    task: tokio::task::JoinHandle<()>,
}

impl MockSsh {
    pub async fn start(config: MockConfig) -> Self {
        Self::start_with_host_key(config, Algorithm::Ed25519).await
    }

    pub async fn start_with_host_key(config: MockConfig, algo: Algorithm) -> Self {
        let host_key = PrivateKey::random(&mut OsRng, algo).unwrap();
        let host_fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let state = Arc::new(Mutex::new(MockState::default()));
        let cfg = Arc::new(server::Config {
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            keys: vec![host_key],
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut srv = MockServer {
            config: Arc::new(config),
            state: state.clone(),
        };
        // run_on_socket 借用 server 与 listener；测试 mock 直接 leak（进程退出回收）
        let srv: &'static mut MockServer = Box::leak(Box::new(srv));
        let listener: &'static tokio::net::TcpListener = Box::leak(Box::new(listener));
        let running = srv.run_on_socket(cfg, listener);
        let shutdown = running.handle();
        let task = tokio::spawn(async move {
            let _ = running.await;
        });
        Self { addr, host_fingerprint, state, shutdown, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub async fn stop(self) {
        self.shutdown.shutdown("test done".into());
        let _ = tokio::time::timeout(Duration::from_secs(3), self.task).await;
    }
}

struct MockServer {
    config: Arc<MockConfig>,
    state: Arc<Mutex<MockState>>,
}

impl server::Server for MockServer {
    type Handler = MockHandler;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> MockHandler {
        MockHandler {
            config: self.config.clone(),
            state: self.state.clone(),
            channels: HashMap::new(),
            stdins: HashMap::new(),
            forwards: HashMap::new(),
            ki_round: 0,
        }
    }
}

/// SFTP 侧把 `root` 当虚拟 `/`（`/f.bin` 落 `root/f.bin`），exec 侧
/// 若直接在真文件系统跑 `test -d '/inbox'`/`scp -t '/tree'`，看到的
/// 却是真 `/inbox`，同一路径两套语义，客户端判断必然错位。把命令里
/// 单引号引用的绝对路径映射进虚拟根，与 SFTP 保持一致（生产代码发
/// 的远端路径一律 shell 单引号引用；相对路径靠 cwd=root 已一致）。
fn map_exec_command(command: &str, root: &Path) -> String {
    let root = root.to_string_lossy().trim_end_matches('/').to_string();
    let mut out = String::with_capacity(command.len() + root.len());
    let mut rest = command;
    while let Some(start) = rest.find('\'') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        // shell 单引号内无转义，'\'' 是关引号+转义引号+开引号；
        // 这里只认整段引用，段内出现该序列时按字面拼回再映射。
        let Some(end) = after.find('\'') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let quoted = &after[..end];
        if quoted.starts_with('/') && !quoted.starts_with(&format!("{root}/")) && quoted != root {
            out.push('\'');
            out.push_str(&root.replace('\'', "'\\''"));
            out.push_str(quoted);
            out.push('\'');
        } else {
            out.push_str(&rest[start..start + end + 2]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

struct MockHandler {
    config: Arc<MockConfig>,
    state: Arc<Mutex<MockState>>,
    channels: HashMap<ChannelId, Channel<Msg>>,
    stdins: HashMap<ChannelId, tokio::sync::mpsc::UnboundedSender<Option<Vec<u8>>>>,
    forwards: HashMap<(String, u32), tokio::task::JoinHandle<()>>,
    ki_round: usize,
}

impl MockHandler {
    fn log_auth(&self, s: String) {
        self.state.lock().unwrap().auth_log.push(s);
    }

    fn spawn_process(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
        command: Option<String>,
    ) {
        let handle = session.handle();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Option<Vec<u8>>>();
        self.stdins.insert(channel, tx);
        let root = self.config.root.clone();
        let state = self.state.clone();
        let open_agent = self.config.open_agent_channel;
        tokio::spawn(async move {
            if open_agent {
                let handle2 = handle.clone();
                let state2 = state.clone();
                tokio::spawn(async move {
                    match handle2.channel_open_agent().await {
                        Ok(mut ch) => {
                            // 发真 agent 协议帧 REQUEST_IDENTITIES，桥接端应回 IDENTITIES_ANSWER
                            let _ = ch.data(&[0u8, 0, 0, 1, 11][..]).await;
                            let mut got = Vec::new();
                            while got.len() < 5 {
                                match tokio::time::timeout(Duration::from_secs(5), ch.wait()).await {
                                    Ok(Some(russh::ChannelMsg::Data { data })) => {
                                        got.extend_from_slice(&data);
                                    }
                                    _ => break,
                                }
                            }
                            state2.lock().unwrap().agent_reply = got;
                            let _ = ch.eof().await;
                            let _ = ch.close().await;
                        }
                        Err(e) => {
                            state2.lock().unwrap().agent_channel_error = Some(e.to_string());
                        }
                    }
                });
            }
            let mut cmd = tokio::process::Command::new("sh");
            if let Some(c) = &command {
                cmd.arg("-c").arg(map_exec_command(c, &root));
            }
            cmd.current_dir(&root)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = handle
                        .extended_data(channel, 1, CryptoVec::from(format!("spawn sh: {e}")))
                        .await;
                    let _ = handle.exit_status_request(channel, 127).await;
                    let _ = handle.eof(channel).await;
                    let _ = handle.close(channel).await;
                    return;
                }
            };
            let mut stdin = child.stdin.take().unwrap();
            let stdin_task = tokio::spawn(async move {
                while let Some(item) = rx.recv().await {
                    match item {
                        Some(data) => {
                            if stdin.write_all(&data).await.is_err() {
                                break;
                            }
                            let _ = stdin.flush().await;
                        }
                        None => break,
                    }
                }
                let _ = stdin.shutdown().await;
            });
            let mut stdout = child.stdout.take().unwrap();
            let h_out = handle.clone();
            let out_task = tokio::spawn(async move {
                let mut buf = [0u8; 16384];
                loop {
                    match stdout.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if h_out
                                .data(channel, CryptoVec::from_slice(&buf[..n]))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
            let mut stderr = child.stderr.take().unwrap();
            let h_err = handle.clone();
            let err_task = tokio::spawn(async move {
                let mut buf = [0u8; 16384];
                loop {
                    match stderr.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if h_err
                                .extended_data(channel, 1, CryptoVec::from_slice(&buf[..n]))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
            let status = child.wait().await;
            let _ = out_task.await;
            let _ = err_task.await;
            stdin_task.abort();
            let code = status.map(|s| s.code().unwrap_or(1) as u32).unwrap_or(1);
            let _ = handle.exit_status_request(channel, code).await;
            let _ = handle.eof(channel).await;
            let _ = handle.close(channel).await;
        });
    }
}

impl server::Handler for MockHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, user: &str) -> Result<Auth, Self::Error> {
        self.log_auth(format!("none:{user}"));
        if self.config.accept_none {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.log_auth(format!("password:{user}"));
        if self.config.password.as_deref() == Some(password) {
            if self.config.partial_password {
                return Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: true,
                });
            }
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        public_key: &russh::keys::ssh_key::PublicKey,
    ) -> Result<Auth, Self::Error> {
        let fp = public_key.fingerprint(HashAlg::Sha256).to_string();
        self.log_auth(format!("publickey:{user}:{fp}"));
        let ok = self.config.accept_any_key
            || self.config.publickey_fingerprint.as_deref() == Some(fp.as_str());
        if ok {
            if self.config.partial_publickey {
                return Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: true,
                });
            }
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        self.log_auth(format!("ki:{user}:round{}", self.ki_round));
        if self.config.ki_rounds.is_empty() {
            return Ok(Auth::reject());
        }
        if let Some(resp) = response {
            let answers: Vec<String> = resp
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .collect();
            let (_, expected) = &self.config.ki_rounds[self.ki_round];
            if &answers != expected {
                return Ok(Auth::reject());
            }
            self.ki_round += 1;
            if self.ki_round >= self.config.ki_rounds.len() {
                return Ok(Auth::Accept);
            }
        }
        let (prompts, _) = &self.config.ki_rounds[self.ki_round];
        Ok(Auth::Partial {
            name: "MFA".into(),
            instructions: "answer prompts".into(),
            prompts: prompts
                .iter()
                .map(|(p, echo)| (std::borrow::Cow::Owned(p.clone()), *echo))
                .collect::<Vec<_>>()
                .into(),
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        // 保留 Channel 供 subsystem 取走；exec/shell 的数据走 handler.data。
        // 为避免 ChannelMsg 缓冲积压，exec/shell 请求时再丢弃（见 exec_request）。
        self.channels.insert(channel.id(), channel);
        Ok(true)
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if self.config.reject_direct_tcpip {
            return Ok(false);
        }
        match tokio::net::TcpStream::connect((host_to_connect, port_to_connect as u16)).await {
            Ok(mut tcp) => {
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                });
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }

    async fn channel_open_direct_streamlocal(
        &mut self,
        channel: Channel<Msg>,
        socket_path: &str,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if self.config.reject_streamlocal {
            return Ok(false);
        }
        #[cfg(unix)]
        match tokio::net::UnixStream::connect(socket_path).await {
            Ok(mut unix) => {
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut unix).await;
                });
                Ok(true)
            }
            Err(_) => Ok(false),
        }
        // Windows 无 Unix socket：streamlocal 通道明确拒绝
        #[cfg(not(unix))]
        {
            let _ = (channel, socket_path);
            Ok(false)
        }
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(tx) = self.stdins.get(&channel) {
            let _ = tx.send(Some(data.to_vec()));
        }
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(tx) = self.stdins.get(&channel) {
            let _ = tx.send(None);
        }
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.remove(&channel);
        if let Some(tx) = self.stdins.remove(&channel) {
            let _ = tx.send(None);
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state.lock().unwrap().pty_sizes.push((col_width, row_height));
        if self.config.reject_pty {
            session.channel_failure(channel)?;
        } else {
            session.channel_success(channel)?;
        }
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .lock()
            .unwrap()
            .window_changes
            .push((col_width, row_height));
        Ok(())
    }

    async fn env_request(
        &mut self,
        channel: ChannelId,
        _variable_name: &str,
        _variable_value: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.config.reject_shell {
            session.channel_failure(channel)?;
            session.close(channel)?;
            return Ok(());
        }
        self.channels.remove(&channel);
        session.channel_success(channel)?;
        self.spawn_process(channel, session, None);
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(data).into_owned();
        self.state.lock().unwrap().exec_log.push(command.clone());
        if self.config.reject_exec {
            session.channel_failure(channel)?;
            session.close(channel)?;
            return Ok(());
        }
        self.channels.remove(&channel);
        session.channel_success(channel)?;
        if let Some((_, stdout, stderr, code)) = self
            .config
            .exec_overrides
            .iter()
            .find(|(needle, _, _, _)| command.contains(needle.as_str()))
            .cloned()
        {
            let handle = session.handle();
            tokio::spawn(async move {
                if !stdout.is_empty() {
                    let _ = handle.data(channel, CryptoVec::from(stdout)).await;
                }
                if !stderr.is_empty() {
                    let _ = handle
                        .extended_data(channel, 1, CryptoVec::from(stderr))
                        .await;
                }
                let _ = handle.exit_status_request(channel, code).await;
                let _ = handle.eof(channel).await;
                let _ = handle.close(channel).await;
            });
            return Ok(());
        }
        self.spawn_process(channel, session, Some(command));
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name != "sftp" || self.config.reject_subsystem {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        let Some(channel) = self.channels.remove(&channel_id) else {
            session.channel_failure(channel_id)?;
            return Ok(());
        };
        session.channel_success(channel_id)?;
        let handler = MockSftp {
            root: self.config.root.clone(),
            config: self.config.clone(),
            handles: HashMap::new(),
            next: 0,
            mode_overrides: HashMap::new(),
        };
        tokio::spawn(async move {
            russh_sftp::server::run(channel.into_stream(), handler).await;
        });
        Ok(())
    }

    async fn agent_request(
        &mut self,
        _channel: ChannelId,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        Ok(!self.config.reject_agent_request)
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if self.config.reject_tcpip_forward {
            return Ok(false);
        }
        let bind_host = if address.is_empty() || address == "localhost" {
            "127.0.0.1"
        } else {
            address
        };
        let listener = match tokio::net::TcpListener::bind((bind_host, *port as u16)).await {
            Ok(l) => l,
            Err(_) => return Ok(false),
        };
        let bound = listener.local_addr().unwrap().port() as u32;
        *port = bound;
        let handle = session.handle();
        let report_addr = self
            .config
            .forward_report_addr
            .clone()
            .unwrap_or_else(|| address.to_string());
        let state = self.state.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut tcp, peer)) = listener.accept().await else {
                    break;
                };
                let handle = handle.clone();
                let report_addr = report_addr.clone();
                let state = state.clone();
                tokio::spawn(async move {
                    state.lock().unwrap().forwarded_opened += 1;
                    match handle
                        .channel_open_forwarded_tcpip(
                            report_addr,
                            bound,
                            peer.ip().to_string(),
                            peer.port() as u32,
                        )
                        .await
                    {
                        Ok(channel) => {
                            let mut stream = channel.into_stream();
                            let _ =
                                tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                        }
                        Err(_) => {
                            let _ = tcp.shutdown().await;
                        }
                    }
                });
            }
        });
        self.forwards.insert((address.to_string(), bound), task);
        if self.config.open_unregistered_forward {
            let handle = session.handle();
            tokio::spawn(async move {
                if let Ok(ch) = handle
                    .channel_open_forwarded_tcpip("127.0.0.1", 59999, "127.0.0.1", 40000)
                    .await
                {
                    let _ = ch.data(&b"nobody"[..]).await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    let _ = ch.close().await;
                }
            });
        }
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if let Some(task) = self.forwards.remove(&(address.to_string(), port)) {
            task.abort();
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

// ---------- SFTP（落 root 目录） ----------

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode,
};

enum SftpHandle {
    File(std::fs::File, PathBuf),
    Dir(Vec<File>),
}

struct MockSftp {
    root: PathBuf,
    config: Arc<MockConfig>,
    handles: HashMap<String, SftpHandle>,
    next: u64,
    /// setstat chmod 记录（Windows 无 mode，attrs 回读靠它；Unix 与真 chmod 一致）
    mode_overrides: HashMap<PathBuf, u32>,
}

impl MockSftp {
    fn resolve(&self, path: &str) -> PathBuf {
        let mut out = self.root.clone();
        for comp in Path::new(path).components() {
            match comp {
                Component::Normal(c) => out.push(c),
                Component::ParentDir => {
                    if out != self.root {
                        out.pop();
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn attrs(&self, path: &Path, follow: bool) -> Result<FileAttributes, StatusCode> {
        let meta = if follow {
            std::fs::metadata(path)
        } else {
            std::fs::symlink_metadata(path)
        }
        .map_err(|e| io_status(&e))?;
        Ok(self.attrs_of(&meta, Some(path)))
    }

    fn attrs_of(&self, meta: &std::fs::Metadata, path: Option<&Path>) -> FileAttributes {
        let mut attrs = FileAttributes::default();
        if !self.config.sftp_omit_size {
            attrs.size = Some(self.config.sftp_size_override.unwrap_or(meta.len()));
        }
        attrs.user = Some("mockuser".into());
        attrs.group = Some("mockgroup".into());
        let mode_override = path.and_then(|p| self.mode_overrides.get(p)).copied();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            attrs.uid = Some(meta.uid());
            attrs.gid = Some(meta.gid());
            attrs.permissions = Some(match mode_override {
                Some(m) => (meta.mode() & 0o170000) | (m & 0o7777),
                None => meta.mode(),
            });
            attrs.mtime = Some(meta.mtime() as u32);
            attrs.atime = Some(meta.atime() as u32);
        }
        #[cfg(not(unix))]
        {
            // Windows 无 uid/gid/mode：合成 SFTP 权限位，chmod 回读走 override
            attrs.uid = Some(0);
            attrs.gid = Some(0);
            let (type_bits, default_mode) = if meta.file_type().is_symlink() {
                (0o120000, 0o777)
            } else if meta.is_dir() {
                (0o040000, 0o755)
            } else if meta.permissions().readonly() {
                (0o100000, 0o444)
            } else {
                (0o100000, 0o644)
            };
            attrs.permissions = Some(type_bits | mode_override.map(|m| m & 0o7777).unwrap_or(default_mode));
            let secs = |t: std::io::Result<std::time::SystemTime>| {
                t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as u32)
            };
            attrs.mtime = secs(meta.modified());
            attrs.atime = secs(meta.accessed());
        }
        attrs
    }

    fn ok(&self, id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".into(),
            language_tag: "en".into(),
        }
    }
}

fn io_status(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl russh_sftp::server::Handler for MockSftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let path = self.resolve(&filename);
        let mut opts = std::fs::OpenOptions::new();
        opts.read(pflags.contains(OpenFlags::READ));
        opts.write(
            pflags.contains(OpenFlags::WRITE)
                || pflags.contains(OpenFlags::APPEND)
                || pflags.contains(OpenFlags::CREATE),
        );
        opts.append(pflags.contains(OpenFlags::APPEND));
        opts.create(pflags.contains(OpenFlags::CREATE));
        opts.truncate(pflags.contains(OpenFlags::TRUNCATE));
        let file = opts.open(&path).map_err(|e| io_status(&e))?;
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.handles.insert(handle.clone(), SftpHandle::File(file, path));
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, StatusCode> {
        self.handles.remove(&handle);
        Ok(self.ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        use std::io::{Read, Seek, SeekFrom};
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::File(file, _)) => {
                file.seek(SeekFrom::Start(offset)).map_err(|e| io_status(&e))?;
                let mut buf = vec![0u8; len as usize];
                let n = file.read(&mut buf).map_err(|e| io_status(&e))?;
                if n == 0 {
                    return Err(StatusCode::Eof);
                }
                buf.truncate(n);
                Ok(Data { id, data: buf })
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        use std::io::{Seek, SeekFrom, Write};
        if self.config.sftp_drop_writes {
            return Ok(self.ok(id));
        }
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::File(file, _)) => {
                file.seek(SeekFrom::Start(offset)).map_err(|e| io_status(&e))?;
                file.write_all(&data).map_err(|e| io_status(&e))?;
                file.flush().map_err(|e| io_status(&e))?;
                Ok(self.ok(id))
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&self.resolve(&path), false)? })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&self.resolve(&path), true)? })
    }

    async fn fstat(&mut self, id: u32, handle: String) -> Result<Attrs, StatusCode> {
        match self.handles.get(&handle) {
            Some(SftpHandle::File(file, path)) => {
                let meta = file.metadata().map_err(|e| io_status(&e))?;
                let path = path.clone();
                Ok(Attrs { id, attrs: self.attrs_of(&meta, Some(&path)) })
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        let path = self.resolve(&path);
        if !path.exists() {
            return Err(StatusCode::NoSuchFile);
        }
        if let Some(mode) = attrs.permissions {
            self.mode_overrides.insert(path.clone(), mode & 0o7777);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & 0o7777))
                    .map_err(|e| io_status(&e))?;
            }
            #[cfg(not(unix))]
            {
                // Windows 只映射只读位，完整 mode 靠 mode_overrides 回读
                if let Ok(meta) = std::fs::metadata(&path) {
                    let mut perms = meta.permissions();
                    perms.set_readonly(mode & 0o200 == 0);
                    let _ = std::fs::set_permissions(&path, perms);
                }
            }
        }
        if attrs.uid.is_some() || attrs.gid.is_some() {
            // mock 不真改属主（无权限），回读仍是原 uid/gid；chmod 路径已真生效。
            let _ = (attrs.uid, attrs.gid);
        }
        if let Some(size) = attrs.size {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|e| io_status(&e))?;
            f.set_len(size).map_err(|e| io_status(&e))?;
        }
        Ok(self.ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        match self.handles.get(&handle) {
            Some(SftpHandle::File(file, _)) => {
                if let Some(size) = attrs.size {
                    file.set_len(size).map_err(|e| io_status(&e))?;
                }
                Ok(self.ok(id))
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        let dir = self.resolve(&path);
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| io_status(&e))? {
            let entry = entry.map_err(|e| io_status(&e))?;
            let meta = std::fs::symlink_metadata(entry.path()).map_err(|e| io_status(&e))?;
            files.push(File::new(
                entry.file_name().to_string_lossy().into_owned(),
                self.attrs_of(&meta, Some(&entry.path())),
            ));
        }
        if self.config.sftp_illegal_name {
            let mut attrs = FileAttributes::default();
            attrs.permissions = Some(0o100644);
            attrs.size = Some(1);
            files.push(File::new("bad/name.txt", attrs));
        }
        files.sort_by(|a, b| a.filename.cmp(&b.filename));
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.handles.insert(handle.clone(), SftpHandle::Dir(files));
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, StatusCode> {
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::Dir(files)) => {
                if files.is_empty() {
                    Err(StatusCode::Eof)
                } else {
                    Ok(Name { id, files: std::mem::take(files) })
                }
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, StatusCode> {
        std::fs::remove_file(self.resolve(&filename)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        std::fs::create_dir(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        std::fs::remove_dir(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        let resolved = self.resolve(&path);
        let rel = resolved
            .strip_prefix(&self.root)
            .map(|p| format!("/{}", p.display()))
            .unwrap_or_else(|_| "/".into());
        Ok(Name { id, files: vec![File::dummy(rel)] })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, StatusCode> {
        let (old, new) = (self.resolve(&oldpath), self.resolve(&newpath));
        if new.exists() {
            // 标准 SFTP rename 拒绝覆盖（OpenSSH 行为），逼客户端走删后改名兜底。
            return Err(StatusCode::Failure);
        }
        std::fs::rename(&old, &new).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn readlink(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        let target = std::fs::read_link(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(Name {
            id,
            files: vec![File::dummy(target.to_string_lossy().into_owned())],
        })
    }

    async fn symlink(
        &mut self,
        id: u32,
        linkpath: String,
        targetpath: String,
    ) -> Result<Status, StatusCode> {
        let link = self.resolve(&linkpath);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&targetpath, &link).map_err(|e| io_status(&e))?;
        #[cfg(windows)]
        {
            // 目标是目录必须 symlink_dir、否则 symlink_file；相对目标按链接父目录解析
            let target_abs = if targetpath.starts_with('/') {
                self.resolve(&targetpath)
            } else {
                link.parent().map(|p| p.join(&targetpath)).unwrap_or_else(|| PathBuf::from(&targetpath))
            };
            if target_abs.is_dir() {
                std::os::windows::fs::symlink_dir(&targetpath, &link)
            } else {
                std::os::windows::fs::symlink_file(&targetpath, &link)
            }
            .map_err(|e| io_status(&e))?;
        }
        #[cfg(not(any(unix, windows)))]
        return Err(StatusCode::OpUnsupported);
        Ok(self.ok(id))
    }
}

// ---------- mock SSH Agent（Unix socket，真签名） ----------

/// 起一个 mock ssh-agent：持有给定私钥，答 REQUEST_IDENTITIES 与 SIGN_REQUEST。
/// 返回 socket 路径。`fail_sign` 时签名回 FAILURE。
#[cfg(unix)]
pub async fn start_mock_agent(
    dir: &Path,
    keys: Vec<PrivateKey>,
    fail_sign: bool,
) -> PathBuf {
    let sock = dir.join(format!("agent-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let keys = keys.clone();
            tokio::spawn(async move {
                loop {
                    let mut len_buf = [0u8; 4];
                    if stream.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let len = u32::from_be_bytes(len_buf) as usize;
                    let mut body = vec![0u8; len];
                    if stream.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    let resp = agent_reply(&body, &keys, fail_sign);
                    let mut frame = (resp.len() as u32).to_be_bytes().to_vec();
                    frame.extend_from_slice(&resp);
                    if stream.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    sock
}

#[cfg(unix)]
fn ssh_string(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
}

#[cfg(unix)]
fn read_ssh_string(buf: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    if buf.len() < *pos + 4 {
        return None;
    }
    let len = u32::from_be_bytes(buf[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if buf.len() < *pos + len {
        return None;
    }
    let out = buf[*pos..*pos + len].to_vec();
    *pos += len;
    Some(out)
}

#[cfg(unix)]
fn agent_reply(body: &[u8], keys: &[PrivateKey], fail_sign: bool) -> Vec<u8> {
    match body.first() {
        Some(11) => {
            // REQUEST_IDENTITIES -> IDENTITIES_ANSWER(12)
            let mut resp = vec![12u8];
            resp.extend_from_slice(&(keys.len() as u32).to_be_bytes());
            for key in keys {
                let blob = key.public_key().to_bytes().unwrap_or_default();
                ssh_string(&mut resp, &blob);
                ssh_string(&mut resp, b"mock-agent-key");
            }
            resp
        }
        Some(13) => {
            // SIGN_REQUEST: string keyblob, string data, u32 flags
            if fail_sign {
                return vec![5]; // FAILURE
            }
            let mut pos = 1usize;
            let Some(_keyblob) = read_ssh_string(body, &mut pos) else {
                return vec![5];
            };
            let Some(data) = read_ssh_string(body, &mut pos) else {
                return vec![5];
            };
            let Some(key) = keys.first() else {
                return vec![5];
            };
            use russh::keys::signature::Signer;
            let Ok(sig) = key.try_sign(&data) else {
                return vec![5];
            };
            let mut blob = Vec::new();
            ssh_string(&mut blob, sig.algorithm().as_str().as_bytes());
            ssh_string(&mut blob, sig.as_bytes());
            let mut resp = vec![14u8]; // SIGN_RESPONSE
            ssh_string(&mut resp, &blob);
            resp
        }
        _ => vec![5],
    }
}

/// 生成一把 ed25519 私钥（测试用）。
pub fn gen_key() -> PrivateKey {
    PrivateKey::random(&mut OsRng, Algorithm::Ed25519).unwrap()
}

pub fn key_fingerprint(key: &PrivateKey) -> String {
    key.public_key().fingerprint(HashAlg::Sha256).to_string()
}

pub fn key_pem(key: &PrivateKey) -> String {
    key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .unwrap()
        .to_string()
}
