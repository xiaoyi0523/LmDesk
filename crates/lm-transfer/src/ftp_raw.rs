//! 原始 FTP 客户端：suppaftp 命令只能发 UTF-8 字符串，GBK 等非 UTF-8
//! 文件名服务器必须按字节发路径，故编码非 UTF-8（或代理+隐式 FTPS）时
//! 走本实现：控制/数据连接、PASV/EPSV/PORT/EPRT、REST/APPE 续传、
//! MLSD/LIST 字节解码、SOCKS5/HTTP CONNECT 代理、显式/隐式 FTPS、
//! 分阶段超时。明文与 TLS 共用同一命令层（流装箱）。

use super::*;
use std::pin::Pin;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;

pub(crate) trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}
pub(crate) type BoxStream = Pin<Box<dyn AsyncStream + Send + Sync>>;

pub(crate) fn encode_text(text: &str, encoding: &str) -> Vec<u8> {
    if encoding.eq_ignore_ascii_case("utf-8") || encoding.eq_ignore_ascii_case("auto") {
        return text.as_bytes().to_vec();
    }
    match encoding_rs::Encoding::for_label(encoding.as_bytes()) {
        Some(enc) => enc.encode(text).0.into_owned(),
        None => text.as_bytes().to_vec(),
    }
}
pub(crate) fn decode_bytes(bytes: &[u8], encoding: &str) -> String {
    if encoding.eq_ignore_ascii_case("auto") {
        if let Ok(s) = std::str::from_utf8(bytes) {
            return s.to_string();
        }
        return encoding_rs::GBK.decode(bytes).0.into_owned();
    }
    match encoding_rs::Encoding::for_label(encoding.as_bytes()) {
        Some(enc) => enc.decode(bytes).0.into_owned(),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// 经代理（或直连）建立到 host:port 的 TCP 连接（带超时）。
pub(crate) async fn tcp_connect_via(
    proxy: Option<&FtpProxy>,
    host: &str,
    port: u16,
    timeout: std::time::Duration,
) -> Result<TcpStream> {
    let fut = async {
        match proxy {
            None => TcpStream::connect((host, port)).await
                .map_err(|e| TransferError::Ftp(format!("连接 {host}:{port} 失败: {e}"))),
            Some(p) if p.kind == "socks5" => {
                let mut s = TcpStream::connect((p.host.as_str(), p.port)).await
                    .map_err(|e| TransferError::Ftp(format!("连接 SOCKS5 代理 {}:{} 失败: {e}", p.host, p.port)))?;
                let has_auth = p.username.as_deref().is_some_and(|u| !u.is_empty());
                let greeting: &[u8] = if has_auth { &[5, 2, 0, 2] } else { &[5, 1, 0] };
                s.write_all(greeting).await?;
                let mut resp = [0u8; 2];
                s.read_exact(&mut resp).await?;
                if resp[0] != 5 || resp[1] == 0xff {
                    return Err(TransferError::Ftp("SOCKS5 代理拒绝认证方式".into()));
                }
                if resp[1] == 2 {
                    let user = p.username.clone().unwrap_or_default();
                    let pass = p.password.clone().unwrap_or_default();
                    let mut auth = vec![1u8, user.len() as u8];
                    auth.extend_from_slice(user.as_bytes());
                    auth.push(pass.len() as u8);
                    auth.extend_from_slice(pass.as_bytes());
                    s.write_all(&auth).await?;
                    let mut r = [0u8; 2];
                    s.read_exact(&mut r).await?;
                    if r[1] != 0 {
                        return Err(TransferError::Ftp("SOCKS5 代理认证失败".into()));
                    }
                }
                // CONNECT 域名形式（代理侧解析）
                let mut req = vec![5u8, 1, 0, 3, host.len() as u8];
                req.extend_from_slice(host.as_bytes());
                req.extend_from_slice(&port.to_be_bytes());
                s.write_all(&req).await?;
                let mut head = [0u8; 4];
                s.read_exact(&mut head).await?;
                if head[1] != 0 {
                    return Err(TransferError::Ftp(format!("SOCKS5 CONNECT 失败（代码 {}）", head[1])));
                }
                let skip = match head[3] {
                    1 => 4 + 2,
                    3 => {
                        let mut l = [0u8; 1];
                        s.read_exact(&mut l).await?;
                        l[0] as usize + 2
                    }
                    4 => 16 + 2,
                    _ => return Err(TransferError::Ftp("SOCKS5 响应地址类型无效".into())),
                };
                let mut buf = vec![0u8; skip];
                s.read_exact(&mut buf).await?;
                Ok(s)
            }
            Some(p) => {
                // HTTP CONNECT
                let mut s = TcpStream::connect((p.host.as_str(), p.port)).await
                    .map_err(|e| TransferError::Ftp(format!("连接 HTTP 代理 {}:{} 失败: {e}", p.host, p.port)))?;
                let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
                if let Some(user) = p.username.as_deref().filter(|u| !u.is_empty()) {
                    let cred = format!("{user}:{}", p.password.clone().unwrap_or_default());
                    // Basic 认证用带填充的标准 base64（nopad 版部分代理会 407）
                    let mut b64 = lm_ssh::base64_encode_nopad(cred.as_bytes());
                    while b64.len() % 4 != 0 {
                        b64.push('=');
                    }
                    req.push_str(&format!("Proxy-Authorization: Basic {b64}\r\n"));
                }
                req.push_str("\r\n");
                s.write_all(req.as_bytes()).await?;
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") && buf.len() < 8192 {
                    if s.read(&mut byte).await? == 0 { break; }
                    buf.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&buf);
                if !text.contains(" 200") {
                    return Err(TransferError::Ftp(format!(
                        "HTTP CONNECT 代理失败: {}", text.lines().next().unwrap_or(""))));
                }
                Ok(s)
            }
        }
    };
    tokio::time::timeout(timeout, fut).await
        .map_err(|_| TransferError::Ftp(format!("连接超时（{} 秒，阶段：连接 {host}:{port}）", timeout.as_secs())))?
}

pub struct RawFtp {
    pub(crate) reader: BufReader<BoxStream>,
    pub(crate) params: FtpParams,
    pub(crate) features: Vec<String>,
}

async fn read_response_from(
    reader: &mut BufReader<BoxStream>,
    expected: &[u16],
    stage: &str,
    timeout: std::time::Duration,
) -> Result<(u16, String)> {
    let fut = async {
        let mut lines = Vec::new();
        loop {
            let mut line = Vec::new();
            let n = reader.read_until(b'\n', &mut line).await
                .map_err(|e| TransferError::Ftp(format!("FTP {stage} 读取响应失败: {e}")))?;
            if n == 0 {
                return Err(TransferError::Ftp(format!("FTP {stage} 连接被服务器关闭")));
            }
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            let code: u16 = text.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
            let more = text.as_bytes().get(3) == Some(&b'-');
            lines.push(text);
            if code != 0 && !more {
                if expected.contains(&code) {
                    return Ok((code, lines.join("\n")));
                }
                return Err(TransferError::Ftp(format!(
                    "FTP {stage} 失败（{code}）: {}", lines.join(" "))));
            }
            if lines.len() > 100 {
                return Err(TransferError::Ftp(format!("FTP {stage} 响应过长")));
            }
        }
    };
    tokio::time::timeout(timeout, fut).await.map_err(|_| {
        TransferError::Ftp(format!("FTP {stage} 超时（{} 秒无响应）", timeout.as_secs()))
    })?
}

impl RawFtp {
    fn io_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.params.read_timeout_secs)
    }
    async fn read_response(&mut self, expected: &[u16], stage: &str) -> Result<(u16, String)> {
        let t = self.io_timeout();
        read_response_from(&mut self.reader, expected, stage, t).await
    }
    pub(crate) async fn cmd_pub(&mut self, bytes: &[u8], expected: &[u16], stage: &str) -> Result<(u16, String)> {
        self.cmd(bytes, expected, stage).await
    }
    async fn cmd(&mut self, bytes: &[u8], expected: &[u16], stage: &str) -> Result<(u16, String)> {
        let w = self.reader.get_mut();
        tokio::time::timeout(
            std::time::Duration::from_secs(self.params.write_timeout_secs),
            async {
                w.write_all(bytes).await?;
                w.write_all(b"\r\n").await?;
                w.flush().await
            },
        )
        .await
        .map_err(|_| TransferError::Ftp(format!("FTP {stage} 写超时")))?
        .map_err(|e| TransferError::Ftp(format!("FTP {stage} 发送失败: {e}")))?;
        self.read_response(expected, stage).await
    }
    fn path_cmd(&self, verb: &str, path: &str) -> Vec<u8> {
        let mut b = verb.as_bytes().to_vec();
        b.push(b' ');
        b.extend_from_slice(&encode_text(path, &self.params.encoding));
        b
    }

    pub async fn connect(params: &FtpParams) -> Result<Self> {
        params.validate()?;
        let timeout = std::time::Duration::from_secs(params.connect_timeout_secs);
        let tcp = tcp_connect_via(params.proxy.as_ref(), &params.host, params.port, timeout).await?;
        let stream: BoxStream = match params.tls_mode {
            FtpTlsMode::Implicit => {
                let connector = build_rustls_connector(params)?;
                let domain = rustls::pki_types::ServerName::try_from(params.tls_domain().to_string())
                    .map_err(|_| TransferError::InvalidParams(format!(
                        "FTPS 证书校验名无效: {}", params.tls_domain())))?;
                let tls = tokio::time::timeout(timeout, connector.connect(domain, tcp)).await
                    .map_err(|_| TransferError::Ftp("隐式 FTPS TLS 握手超时".into()))?
                    .map_err(|e| TransferError::Ftp(format!("隐式 FTPS TLS 握手失败（证书校验）: {e}")))?;
                Box::pin(tls)
            }
            FtpTlsMode::Explicit => {
                // 明文读欢迎语 -> AUTH TLS -> TLS 握手（密码不走明文）
                let mut reader = BufReader::new(Box::pin(tcp) as BoxStream);
                read_response_from(&mut reader, &[220], "欢迎语", timeout).await?;
                reader.get_mut().write_all(b"AUTH TLS\r\n").await?;
                reader.get_mut().flush().await?;
                read_response_from(&mut reader, &[234], "AUTH TLS", timeout).await?;
                // BufReader 内可能有预读字节（服务器不应在 234 后先发数据）；
                // 有则报错避免静默丢数据。inner 是装箱 TcpStream 无法下转，
                // 故显式 FTPS 在 FtpClient 层走 suppaftp；raw 仅处理
                // 隐式/明文。走到这里说明路由错误，明确报错。
                return Err(TransferError::InvalidParams(
                    "显式 FTPS 请走标准客户端路径（编码设为 utf-8/auto）".into()));
            }
            FtpTlsMode::None => Box::pin(tcp),
        };
        let mut client = Self {
            reader: BufReader::new(stream),
            params: params.clone(),
            features: Vec::new(),
        };
        client.read_response(&[220], "欢迎语").await?;
        if params.tls_mode == FtpTlsMode::Implicit {
            let _ = client.cmd(b"PBSZ 0", &[200], "PBSZ").await;
            let _ = client.cmd(b"PROT P", &[200], "PROT P").await;
        }
        let (code, _) = client
            .cmd(format!("USER {}", params.username).as_bytes(), &[230, 331], "登录")
            .await?;
        if code == 331 {
            client.cmd(format!("PASS {}", params.password).as_bytes(), &[230], "登录").await?;
        }
        // FEAT 探测（MLSD/UTF8/REST），失败不阻断
        if let Ok((_, text)) = client.cmd(b"FEAT", &[211], "FEAT").await {
            client.features = text.lines().map(|l| l.trim().to_ascii_uppercase()).collect();
        }
        if params.encoding.eq_ignore_ascii_case("auto")
            && client.features.iter().any(|f| f.contains("UTF8"))
        {
            let _ = client.cmd(b"OPTS UTF8 ON", &[200, 202], "OPTS UTF8").await;
        }
        let _ = client.cmd(b"TYPE I", &[200], "TYPE I").await;
        Ok(client)
    }

    pub fn supports_mlsd(&self) -> bool {
        self.features.iter().any(|f| f.contains("MLST") || f.contains("MLSD"))
    }

    /// 被动模式协商数据连接目标（EPSV 优先，失败回退 PASV），只协商不连接。
    async fn negotiate_passive(&mut self) -> Result<(String, u16)> {
        if let Ok((_, text)) = self.cmd(b"EPSV", &[229], "EPSV").await {
            if let Some(port) = parse_epsv(&text) {
                return Ok((self.params.host.clone(), port));
            }
        }
        let (_, text) = self.cmd(b"PASV", &[227], "PASV").await?;
        parse_pasv(&text).ok_or_else(|| {
            TransferError::Ftp(format!("PASV 响应无法解析: {text}"))
        })
    }

    async fn connect_passive(&self, target: &(String, u16)) -> Result<BoxStream> {
        let tcp = tcp_connect_via(
            self.params.proxy.as_ref(), &target.0, target.1, self.io_timeout()).await?;
        self.wrap_data_tls(tcp).await
    }

    async fn wrap_data_tls(&self, tcp: TcpStream) -> Result<BoxStream> {
        if self.params.tls_mode == FtpTlsMode::None {
            return Ok(Box::pin(tcp));
        }
        let connector = build_rustls_connector(&self.params)?;
        let domain = rustls::pki_types::ServerName::try_from(self.params.tls_domain().to_string())
            .map_err(|_| TransferError::InvalidParams("FTPS 证书校验名无效".into()))?;
        let tls = tokio::time::timeout(self.io_timeout(), connector.connect(domain, tcp)).await
            .map_err(|_| TransferError::Ftp("FTPS 数据连接 TLS 握手超时".into()))?
            .map_err(|e| TransferError::Ftp(format!("FTPS 数据连接 TLS 握手失败: {e}")))?;
        Ok(Box::pin(tls))
    }

    /// 主动模式监听地址：用 UDP 探路由选本地 IP 并绑定它，
    /// EPRT/PORT 广播的必须是服务器能回连的真实地址，不能是 0.0.0.0。
    async fn active_listener(&self) -> Result<tokio::net::TcpListener> {
        let (host, port) = match &self.params.proxy {
            Some(proxy) => (proxy.host.as_str(), proxy.port),
            None => (self.params.host.as_str(), self.params.port),
        };
        // UDP connect 只选路由不发包；IPv4 探不到再试 IPv6
        let probe = std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| s.connect((host, port)).map(|_| s))
            .or_else(|_| {
                std::net::UdpSocket::bind("[::]:0")
                    .and_then(|s| s.connect((host, port)).map(|_| s))
            })
            .map_err(|e| {
                TransferError::Ftp(format!("主动模式探测本地地址失败（{host}:{port}）: {e}"))
            })?;
        let ip = probe.local_addr()?.ip();
        Ok(tokio::net::TcpListener::bind((ip, 0)).await?)
    }

    /// 发数据命令并返回数据流（处理主动模式 accept 时序）。
    async fn data_command(&mut self, bytes: &[u8], stage: &str) -> Result<BoxStream> {
        if self.params.mode == FtpMode::Active {
            let listener = self.active_listener().await?;
            let addr = listener.local_addr()?;
            let proto = if addr.is_ipv6() { 2 } else { 1 };
            let eprt = format!("EPRT |{proto}|{}|{}|", addr.ip(), addr.port());
            if self.cmd(eprt.as_bytes(), &[200], "EPRT").await.is_err() {
                let ip = match addr.ip() {
                    std::net::IpAddr::V4(v4) => v4.octets(),
                    _ => return Err(TransferError::Ftp("主动模式 PORT 仅支持 IPv4".into())),
                };
                let port_cmd = format!("PORT {},{},{},{},{},{}",
                    ip[0], ip[1], ip[2], ip[3], addr.port() >> 8, addr.port() & 0xff);
                self.cmd(port_cmd.as_bytes(), &[200], "PORT").await?;
            }
            // 先发传输命令（150），再 accept 回连
            let w = self.reader.get_mut();
            w.write_all(bytes).await?;
            w.write_all(b"\r\n").await?;
            w.flush().await?;
            self.read_response(&[150, 125], stage).await?;
            let (tcp, _) = tokio::time::timeout(self.io_timeout(), listener.accept()).await
                .map_err(|_| TransferError::Ftp("主动模式等待服务器回连超时".into()))?
                .map_err(|e| TransferError::Ftp(format!("主动模式 accept 失败: {e}")))?;
            return self.wrap_data_tls(tcp).await;
        }
        let target = self.negotiate_passive().await?;
        if self.params.tls_mode == FtpTlsMode::None {
            // 明文：先连数据连接再发传输命令（多数服务器的习惯时序）
            let data = self.connect_passive(&target).await?;
            let w = self.reader.get_mut();
            w.write_all(bytes).await?;
            w.write_all(b"\r\n").await?;
            w.flush().await?;
            self.read_response(&[150, 125], stage).await?;
            return Ok(data);
        }
        // FTPS 数据连接要做 TLS 握手，服务器 accept 后才有 ServerHello：
        // 必须先发传输命令、读到 150，再连数据连接握手，否则握手干等超时。
        // 传输命令被拒（550 等）时数据连接还没建，不留半开连接。
        let w = self.reader.get_mut();
        w.write_all(bytes).await?;
        w.write_all(b"\r\n").await?;
        w.flush().await?;
        self.read_response(&[150, 125], stage).await?;
        self.connect_passive(&target).await
    }

    async fn finish_data(&mut self, data: BoxStream, stage: &str) -> Result<()> {
        drop(data);
        self.read_response(&[226, 250], stage).await.map(|_| ())
    }

    pub async fn list_lines(&mut self, path: Option<&str>) -> Result<(Vec<String>, bool)> {
        // MLSD 优先（FEAT 声明或直接试），失败回退 LIST
        for (verb, mlsd) in [("MLSD", true), ("LIST", false)] {
            if mlsd && !self.features.is_empty() && !self.supports_mlsd() {
                continue;
            }
            let cmd = match path {
                Some(p) if !p.is_empty() => self.path_cmd(verb, p),
                _ => verb.as_bytes().to_vec(),
            };
            match self.data_command(&cmd, "列目录").await {
                Ok(mut data) => {
                    let mut buf = Vec::new();
                    let read = tokio::time::timeout(self.io_timeout(), data.read_to_end(&mut buf)).await;
                    let finish = self.finish_data(data, "列目录").await;
                    match (read, finish) {
                        (Ok(Ok(_)), Ok(())) => {
                            let text = decode_bytes(&buf, &self.params.encoding);
                            let lines = text.lines().map(|l| l.to_string()).collect();
                            return Ok((lines, mlsd));
                        }
                        _ if mlsd => continue,
                        (Err(_), _) => return Err(TransferError::Ftp("列目录读超时".into())),
                        (_, Err(e)) => return Err(e),
                        (Ok(Err(e)), _) => return Err(e.into()),
                    }
                }
                Err(_) if mlsd => continue,
                Err(e) => return Err(e),
            }
        }
        Err(TransferError::Ftp("列目录失败（MLSD/LIST 均不可用）".into()))
    }

    pub async fn size(&mut self, path: &str) -> Result<u64> {
        let cmd = self.path_cmd("SIZE", path);
        let (_, text) = self.cmd(&cmd, &[213], "SIZE").await?;
        text.split_whitespace().last()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| TransferError::Ftp(format!("SIZE 响应无法解析: {text}")))
    }

    pub async fn simple(&mut self, verb: &str, path: &str, stage: &str) -> Result<()> {
        let cmd = self.path_cmd(verb, path);
        self.cmd(&cmd, &[200, 250, 257], stage).await.map(|_| ())
    }

    pub async fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let cmd = self.path_cmd("RNFR", from);
        self.cmd(&cmd, &[350], "RNFR").await?;
        let cmd = self.path_cmd("RNTO", to);
        self.cmd(&cmd, &[250], "RNTO").await.map(|_| ())
    }

    pub async fn download_to(
        &mut self,
        remote: &str,
        file: &mut tokio::fs::File,
        total: u64,
        offset: u64,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        if offset > 0 {
            // REST 续传；服务器拒绝时明确报错（不静默整文件重传）
            self.cmd(format!("REST {offset}").as_bytes(), &[350], "REST 续传").await
                .map_err(|e| TransferError::Ftp(format!(
                    "服务器拒绝 REST 断点续传（偏移 {offset}）: {e}；半成品已保留，可删除后重新下载")))?;
        }
        let cmd = self.path_cmd("RETR", remote);
        let mut data = self.data_command(&cmd, "下载").await?;
        let copied = copy_cancellable_from(
            &mut data, file, total, offset, cancel, emit_initial,
            Some(self.io_timeout()), cb,
        ).await;
        match copied {
            Ok(n) => {
                self.finish_data(data, "下载").await?;
                Ok(n)
            }
            Err(e) => {
                drop(data);
                // 取消后控制连接可能有未读 226，丢弃后续响应尝试同步（短超时）
                let _ = read_response_from(&mut self.reader, &[226, 250, 426, 550],
                    "下载中止", std::time::Duration::from_millis(800)).await;
                Err(map_copy_err(e))
            }
        }
    }

    pub async fn upload_from(
        &mut self,
        file: &mut tokio::fs::File,
        remote: &str,
        total: u64,
        offset: u64,
        cancel: Option<&TransferCancel>,
        emit_initial: bool,
        cb: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        // APPE 追加续传（offset>0）；STOR 新建（offset=0，写 .part）
        let verb = if offset > 0 { "APPE" } else { "STOR" };
        let cmd = self.path_cmd(verb, remote);
        let mut data = self.data_command(&cmd, "上传").await
            .map_err(|e| {
                if offset > 0 {
                    TransferError::Ftp(format!(
                        "服务器拒绝 APPE 断点续传（偏移 {offset}）: {e}；半成品已保留"))
                } else { e }
            })?;
        let copied = copy_cancellable_from(
            file, &mut data, total, offset, cancel, emit_initial,
            Some(self.io_timeout()), cb,
        ).await;
        match copied {
            Ok(n) => {
                data.flush().await?;
                self.finish_data(data, "上传").await?;
                Ok(n)
            }
            Err(e) => {
                drop(data);
                let _ = read_response_from(&mut self.reader, &[226, 250, 426, 550],
                    "上传中止", std::time::Duration::from_millis(800)).await;
                Err(map_copy_err(e))
            }
        }
    }

    pub async fn quit(&mut self) -> Result<()> {
        let _ = self.cmd(b"QUIT", &[221], "QUIT").await;
        Ok(())
    }
}

pub(crate) fn parse_pasv(text: &str) -> Option<(String, u16)> {
    let start = text.find('(')?;
    let end = text.find(')')?;
    let nums: Vec<u16> = text[start + 1..end]
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    if nums.len() != 6 {
        return None;
    }
    Some((
        format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]),
        (nums[4] << 8) | nums[5],
    ))
}
pub(crate) fn parse_epsv(text: &str) -> Option<u16> {
    // 229 Entering Extended Passive Mode (|||port|)
    let start = text.find('(')?;
    let end = text.find(')')?;
    text[start + 1..end].split('|').filter_map(|v| v.trim().parse().ok()).next()
}
