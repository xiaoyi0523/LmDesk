//! 测试专用落盘 FTP/FTPS mock 服务器 + SOCKS5/HTTP 代理 mock。
#![allow(dead_code)]

use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

/// 服务器证书链（叶子 CA:FALSE + SAN localhost/127.0.0.1，签发 CA 附后）。
/// 叶子不能用 CA:TRUE 自签证书冒充：webpki 会以 CaUsedAsEndEntity 拒绝。
pub const FTPS_CERT_PEM: &str = include_str!("ftps-cert.pem");
pub const FTPS_KEY_PEM: &str = include_str!("ftps-key.pem");
/// 签发叶子的测试 CA，客户端 tls_ca_cert_path 指向它做真校验。
pub const FTPS_CA_PEM: &str = include_str!("ftps-ca.pem");

#[derive(Clone, Default)]
pub struct FtpMockConfig {
    pub root: PathBuf,
    pub username: String,
    pub password: String,
    pub feat_mlsd: bool,
    pub feat_utf8: bool,
    pub reject_mlsd: bool,
    pub reject_epsv: bool,
    pub reject_eprt: bool,
    pub reject_feat: bool,
    pub login_fail: bool,
    pub welcome_code: u16,
    pub multiline_welcome: bool,
    /// None=明文；Some(true)=隐式 TLS；Some(false)=显式 AUTH TLS。
    pub tls: Option<bool>,
    /// LIST/MLSD 文件名按 GBK 编码输出，命令路径按 GBK 解码。
    pub gbk_names: bool,
}

pub struct FtpMock {
    pub addr: std::net::SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl FtpMock {
    pub async fn start(config: FtpMockConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = Arc::new(config);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { break };
                let config = config.clone();
                tokio::spawn(async move {
                    let _ = handle_client(stream, config).await;
                });
            }
        });
        Self { addr, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn stop(self) {
        self.task.abort();
    }
}

enum BoxStream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}
impl AsyncRead for BoxStream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            BoxStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            BoxStream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}
impl AsyncWrite for BoxStream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            BoxStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            BoxStream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            BoxStream::Plain(s) => Pin::new(s).poll_flush(cx),
            BoxStream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            BoxStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            BoxStream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

fn tls_acceptor() -> tokio_rustls::TlsAcceptor {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs: Vec<CertificateDer<'static>> = rustls_pem_certs(FTPS_CERT_PEM);
    let key = rustls_pem_key(FTPS_KEY_PEM);
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(config))
}

fn pem_blocks(pem: &str, label: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    for line in pem.lines() {
        if line.contains(&format!("BEGIN {label}")) {
            cur = Some(String::new());
        } else if line.contains(&format!("END {label}")) {
            if let Some(b64) = cur.take() {
                out.push(b64_decode(&b64));
            }
        } else if let Some(b64) = &mut cur {
            b64.push_str(line.trim());
        }
    }
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut vals = Vec::new();
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        vals.push(v);
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        let mut acc = 0u32;
        for (i, v) in chunk.iter().enumerate() {
            acc |= (*v as u32) << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    out
}

fn rustls_pem_certs(pem: &str) -> Vec<rustls::pki_types::CertificateDer<'static>> {
    pem_blocks(pem, "CERTIFICATE")
        .into_iter()
        .map(rustls::pki_types::CertificateDer::from)
        .collect()
}

fn rustls_pem_key(pem: &str) -> rustls::pki_types::PrivateKeyDer<'static> {
    let der = pem_blocks(pem, "PRIVATE KEY").into_iter().next().unwrap();
    rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(der))
}

struct Session {
    config: Arc<FtpMockConfig>,
    cwd: PathBuf,
    passive: Option<TcpListener>,
    active: Option<std::net::SocketAddr>,
    rest_offset: u64,
    rnfr: Option<PathBuf>,
    prot_p: bool,
    user_ok: bool,
}

impl Session {
    fn resolve(&self, arg: &[u8]) -> PathBuf {
        let text = decode_path(arg, self.config.gbk_names);
        let mut out = if text.starts_with('/') {
            self.config.root.clone()
        } else {
            self.cwd.clone()
        };
        for comp in Path::new(&text).components() {
            match comp {
                Component::Normal(c) => out.push(c),
                Component::ParentDir => {
                    if out != self.config.root {
                        out.pop();
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn display_cwd(&self) -> String {
        let rel = self.cwd.strip_prefix(&self.config.root).unwrap_or(Path::new(""));
        format!("/{}", rel.display())
    }
}

fn decode_path(bytes: &[u8], gbk: bool) -> String {
    if gbk {
        let (text, _, _) = encoding_rs::GBK.decode(bytes);
        text.into_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn encode_name(name: &str, gbk: bool) -> Vec<u8> {
    if gbk {
        let (bytes, _, _) = encoding_rs::GBK.encode(name);
        bytes.into_owned()
    } else {
        name.as_bytes().to_vec()
    }
}

async fn handle_client(stream: TcpStream, config: Arc<FtpMockConfig>) -> std::io::Result<()> {
    let mut boxed: BoxStream = if config.tls == Some(true) {
        let tls = tls_acceptor().accept(stream).await?;
        BoxStream::Tls(Box::new(tls))
    } else {
        BoxStream::Plain(stream)
    };
    let mut session = Session {
        cwd: config.root.clone(),
        config: config.clone(),
        passive: None,
        active: None,
        rest_offset: 0,
        rnfr: None,
        prot_p: false,
        user_ok: false,
    };
    let welcome = if config.welcome_code == 0 { 220 } else { config.welcome_code };
    if config.multiline_welcome {
        write_line(&mut boxed, format!("{welcome}-mock ftp ready").as_bytes()).await?;
        write_line(&mut boxed, format!("{welcome} ready").as_bytes()).await?;
    } else {
        write_line(&mut boxed, format!("{welcome} mock ftp ready").as_bytes()).await?;
    }
    let mut reader = BufReader::new(boxed);
    loop {
        let mut line = Vec::new();
        let n = reader.read_until(b'\n', &mut line).await?;
        if n == 0 {
            break;
        }
        while line.last().is_some_and(|b| *b == b'\r' || *b == b'\n') {
            line.pop();
        }
        let (cmd_raw, arg): (&[u8], &[u8]) = match line.iter().position(|b| *b == b' ') {
            Some(pos) => (&line[..pos], &line[pos + 1..]),
            None => (&line[..], &[]),
        };
        let cmd = String::from_utf8_lossy(cmd_raw).to_ascii_uppercase();
        let arg = arg.to_vec();
        let stream = reader.get_mut();
        match cmd.as_str() {
            "USER" => {
                session.user_ok = decode_path(&arg, false) == config.username;
                reply(stream, 331, "password required").await?;
            }
            "PASS" => {
                if config.login_fail || !session.user_ok || decode_path(&arg, false) != config.password {
                    reply(stream, 530, "login incorrect").await?;
                } else {
                    reply(stream, 230, "logged in").await?;
                }
            }
            "FEAT" => {
                if config.reject_feat {
                    reply(stream, 502, "no feat").await?;
                } else {
                    write_line(stream, b"211-Features:").await?;
                    if config.feat_utf8 {
                        write_line(stream, b" UTF8").await?;
                    }
                    if config.feat_mlsd {
                        write_line(stream, b" MLST type*;size*;modify*;unix.mode*;").await?;
                    }
                    write_line(stream, b" SIZE").await?;
                    write_line(stream, b" REST STREAM").await?;
                    write_line(stream, b"211 End").await?;
                }
            }
            "OPTS" | "TYPE" | "NOOP" | "PBSZ" => reply(stream, 200, "ok").await?,
            "PROT" => {
                session.prot_p = decode_path(&arg, false).eq_ignore_ascii_case("P");
                reply(stream, 200, "ok").await?;
            }
            "AUTH" => {
                if config.tls == Some(false) {
                    reply(stream, 234, "proceed with negotiation").await?;
                    // 把 BufReader 里未读字节丢弃（客户端此时不会发多余数据）
                    let inner = reader.into_inner();
                    match inner {
                        BoxStream::Plain(tcp) => {
                            let tls = tls_acceptor().accept(tcp).await?;
                            reader = BufReader::new(BoxStream::Tls(Box::new(tls)));
                        }
                        BoxStream::Tls(_) => return Ok(()),
                    }
                } else {
                    reply(stream, 502, "auth not supported").await?;
                }
            }
            "SYST" => reply(stream, 215, "UNIX Type: L8").await?,
            "PWD" | "XPWD" => {
                let cwd = session.display_cwd();
                reply(stream, 257, &format!("\"{cwd}\" is current directory")).await?;
            }
            "CWD" => {
                let path = session.resolve(&arg);
                if path.is_dir() {
                    session.cwd = path;
                    reply(stream, 250, "cwd ok").await?;
                } else {
                    reply(stream, 550, "no such directory").await?;
                }
            }
            "CDUP" => {
                if session.cwd != config.root {
                    session.cwd.pop();
                }
                reply(stream, 250, "cdup ok").await?;
            }
            "PASV" => {
                let listener = TcpListener::bind("127.0.0.1:0").await?;
                let port = listener.local_addr()?.port();
                session.passive = Some(listener);
                session.active = None;
                reply(
                    stream,
                    227,
                    &format!("Entering Passive Mode (127,0,0,1,{},{})", port / 256, port % 256),
                )
                .await?;
            }
            "EPSV" => {
                if config.reject_epsv {
                    reply(stream, 502, "epsv not supported").await?;
                } else {
                    let listener = TcpListener::bind("127.0.0.1:0").await?;
                    let port = listener.local_addr()?.port();
                    session.passive = Some(listener);
                    session.active = None;
                    reply(stream, 229, &format!("Entering Extended Passive Mode (|||{port}|)")).await?;
                }
            }
            "PORT" => {
                let text = decode_path(&arg, false);
                let nums: Vec<u16> = text.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                if nums.len() == 6 {
                    session.active = Some(
                        format!("{}.{}.{}.{}:{}", nums[0], nums[1], nums[2], nums[3], nums[4] * 256 + nums[5])
                            .parse()
                            .unwrap(),
                    );
                    session.passive = None;
                    reply(stream, 200, "port ok").await?;
                } else {
                    reply(stream, 501, "bad port").await?;
                }
            }
            "EPRT" => {
                if config.reject_eprt {
                    reply(stream, 502, "eprt not supported").await?;
                } else {
                    // |1|127.0.0.1|port|
                    let text = decode_path(&arg, false);
                    let parts: Vec<&str> = text.split('|').collect();
                    if parts.len() >= 4 {
                        if let Ok(port) = parts[3].parse::<u16>() {
                            session.active = Some(format!("{}:{}", parts[2], port).parse().unwrap());
                            session.passive = None;
                            reply(stream, 200, "eprt ok").await?;
                            continue;
                        }
                    }
                    reply(stream, 501, "bad eprt").await?;
                }
            }
            "SIZE" => {
                let path = session.resolve(&arg);
                match std::fs::metadata(&path) {
                    Ok(m) if m.is_file() => reply(stream, 213, &m.len().to_string()).await?,
                    _ => reply(stream, 550, "no such file").await?,
                }
            }
            "MDTM" => {
                let path = session.resolve(&arg);
                if path.exists() {
                    reply(stream, 213, "20260101000000").await?;
                } else {
                    reply(stream, 550, "no such file").await?;
                }
            }
            "REST" => {
                session.rest_offset = decode_path(&arg, false).trim().parse().unwrap_or(0);
                reply(stream, 350, "restart ok").await?;
            }
            "LIST" | "NLST" | "MLSD" => {
                if cmd == "MLSD" && config.reject_mlsd {
                    reply(stream, 502, "mlsd not supported").await?;
                    continue;
                }
                let path = if arg.is_empty() || arg == b"-a" || arg == b"-la" {
                    session.cwd.clone()
                } else {
                    let a: &[u8] = if arg.starts_with(b"-") {
                        match arg.iter().position(|b| *b == b' ') {
                            Some(pos) => &arg[pos + 1..],
                            None => &[],
                        }
                    } else {
                        &arg
                    };
                    if a.is_empty() {
                        session.cwd.clone()
                    } else {
                        session.resolve(a)
                    }
                };
                let mut payload: Vec<u8> = Vec::new();
                let entries: Vec<(String, std::fs::Metadata)> = if path.is_dir() {
                    let mut v = Vec::new();
                    if let Ok(rd) = std::fs::read_dir(&path) {
                        for e in rd.flatten() {
                            if let Ok(m) = std::fs::symlink_metadata(e.path()) {
                                v.push((e.file_name().to_string_lossy().into_owned(), m));
                            }
                        }
                    }
                    v.sort_by(|a, b| a.0.cmp(&b.0));
                    v
                } else if path.exists() {
                    vec![(
                        path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        std::fs::symlink_metadata(&path).unwrap(),
                    )]
                } else {
                    reply(stream, 550, "no such path").await?;
                    continue;
                };
                for (name, meta) in &entries {
                    // MLSD unix.mode：Unix 读真 mode，Windows 合成 755/644
                    #[cfg(unix)]
                    let unix_mode = {
                        use std::os::unix::fs::MetadataExt;
                        meta.mode() & 0o7777
                    };
                    #[cfg(not(unix))]
                    let unix_mode: u32 = if meta.is_dir() { 0o755 } else { 0o644 };
                    let line = if cmd == "MLSD" {
                        let ty = if meta.is_dir() {
                            "dir"
                        } else if meta.file_type().is_symlink() {
                            "OS.unix=symlink"
                        } else {
                            "file"
                        };
                        format!(
                            "type={ty};size={};modify=20260101000000;unix.mode={:o};unix.owner=mock;unix.group=mock; ",
                            meta.len(),
                            unix_mode
                        )
                        .into_bytes()
                    } else if cmd == "NLST" {
                        Vec::new()
                    } else {
                        let kind = if meta.is_dir() {
                            'd'
                        } else if meta.file_type().is_symlink() {
                            'l'
                        } else {
                            '-'
                        };
                        format!(
                            "{kind}rw-r--r-- 1 mock mock {} Jan 01 2026 ",
                            meta.len()
                        )
                        .into_bytes()
                    };
                    payload.extend_from_slice(&line);
                    payload.extend_from_slice(&encode_name(name, config.gbk_names));
                    payload.extend_from_slice(b"\r\n");
                }
                transfer_out(&mut session, stream, &payload).await?;
            }
            "RETR" => {
                let path = session.resolve(&arg);
                match std::fs::read(&path) {
                    Ok(data) => {
                        let offset = (session.rest_offset as usize).min(data.len());
                        session.rest_offset = 0;
                        transfer_out(&mut session, stream, &data[offset..]).await?;
                    }
                    Err(_) => reply(stream, 550, "no such file").await?,
                }
            }
            "STOR" | "APPE" => {
                let path = session.resolve(&arg);
                let append = cmd == "APPE";
                match open_data(&mut session, stream).await {
                    Some(mut data_stream) => {
                        let mut data = Vec::new();
                        let _ = data_stream.read_to_end(&mut data).await;
                        drop(data_stream);
                        let result = if append {
                            use std::io::Write as _;
                            std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&path)
                                .and_then(|mut f| f.write_all(&data))
                        } else {
                            std::fs::write(&path, &data)
                        };
                        match result {
                            Ok(()) => reply(stream, 226, "transfer complete").await?,
                            Err(e) => reply(stream, 550, &format!("write failed: {e}")).await?,
                        }
                    }
                    None => reply(stream, 425, "no data connection").await?,
                }
            }
            "DELE" => {
                let path = session.resolve(&arg);
                match std::fs::remove_file(&path) {
                    Ok(()) => reply(stream, 250, "deleted").await?,
                    Err(_) => reply(stream, 550, "delete failed").await?,
                }
            }
            "RMD" | "XRMD" => {
                let path = session.resolve(&arg);
                match std::fs::remove_dir(&path) {
                    Ok(()) => reply(stream, 250, "removed").await?,
                    Err(_) => reply(stream, 550, "remove failed").await?,
                }
            }
            "MKD" | "XMKD" => {
                let path = session.resolve(&arg);
                match std::fs::create_dir(&path) {
                    Ok(()) => reply(stream, 257, "created").await?,
                    Err(_) => reply(stream, 550, "mkdir failed").await?,
                }
            }
            "RNFR" => {
                let path = session.resolve(&arg);
                if path.exists() {
                    session.rnfr = Some(path);
                    reply(stream, 350, "ready for rnto").await?;
                } else {
                    reply(stream, 550, "no such path").await?;
                }
            }
            "RNTO" => {
                let to = session.resolve(&arg);
                match session.rnfr.take() {
                    Some(from) => match std::fs::rename(&from, &to) {
                        Ok(()) => reply(stream, 250, "renamed").await?,
                        Err(_) => reply(stream, 550, "rename failed").await?,
                    },
                    None => reply(stream, 503, "rnfr first").await?,
                }
            }
            "SITE" => {
                // SITE CHMOD 644 path：路径是原始字节（GBK 时不能先解码成
                // UTF-8 再喂 resolve 二次按 GBK 解，会变乱码找不到文件），
                // 且路径可含空格，只切前两个空白分隔符。
                let mut fields = arg.splitn(3, |b| *b == b' ');
                let verb = fields.next().unwrap_or(&[]);
                let mode_arg = fields.next().unwrap_or(&[]);
                let path_arg = fields.next().unwrap_or(&[]);
                if verb.eq_ignore_ascii_case(b"CHMOD") && !path_arg.is_empty() {
                    let mode = u32::from_str_radix(
                        std::str::from_utf8(mode_arg).unwrap_or(""),
                        8,
                    )
                    .unwrap_or(0o644);
                    let path = session.resolve(path_arg);
                    #[cfg(unix)]
                    let chmod_result = {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                    };
                    #[cfg(not(unix))]
                    let chmod_result = std::fs::metadata(&path).and_then(|meta| {
                        let mut perms = meta.permissions();
                        perms.set_readonly(mode & 0o200 == 0);
                        std::fs::set_permissions(&path, perms)
                    });
                    match chmod_result {
                        Ok(()) => reply(stream, 200, "chmod ok").await?,
                        Err(_) => reply(stream, 550, "chmod failed").await?,
                    }
                } else {
                    reply(stream, 502, "site not supported").await?;
                }
            }
            "QUIT" => {
                reply(stream, 221, "bye").await?;
                break;
            }
            _ => reply(stream, 502, "not implemented").await?,
        }
    }
    Ok(())
}

async fn write_line(stream: &mut BoxStream, line: &[u8]) -> std::io::Result<()> {
    stream.write_all(line).await?;
    stream.write_all(b"\r\n").await?;
    stream.flush().await
}

async fn reply(stream: &mut BoxStream, code: u16, text: &str) -> std::io::Result<()> {
    write_line(stream, format!("{code} {text}").as_bytes()).await
}

async fn open_data(session: &mut Session, stream: &mut BoxStream) -> Option<BoxStream> {
    // 先回 150 再接数据连接（与多数 FTP 服务器一致）
    let _ = reply(stream, 150, "opening data connection").await;
    let tcp = if let Some(listener) = session.passive.take() {
        match tokio::time::timeout(Duration::from_secs(10), listener.accept()).await {
            Ok(Ok((s, _))) => s,
            _ => return None,
        }
    } else if let Some(addr) = session.active.take() {
        match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr)).await {
            Ok(Ok(s)) => s,
            _ => return None,
        }
    } else {
        return None;
    };
    if session.prot_p {
        match tls_acceptor().accept(tcp).await {
            Ok(tls) => Some(BoxStream::Tls(Box::new(tls))),
            Err(_) => None,
        }
    } else {
        Some(BoxStream::Plain(tcp))
    }
}

async fn transfer_out(session: &mut Session, stream: &mut BoxStream, payload: &[u8]) -> std::io::Result<()> {
    match open_data(session, stream).await {
        Some(mut data) => {
            data.write_all(payload).await?;
            data.shutdown().await?;
            drop(data);
            reply(stream, 226, "transfer complete").await
        }
        None => reply(stream, 425, "no data connection").await,
    }
}

// ---------- 代理 mock ----------

/// SOCKS5 代理：支持无认证与用户名密码，CONNECT 到目标后双向转发。
pub async fn start_socks5_proxy(expect_auth: Option<(String, String)>, fail_connect: bool) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut client, _)) = listener.accept().await else { break };
            let expect_auth = expect_auth.clone();
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if client.read_exact(&mut head).await.is_err() {
                    return;
                }
                let nmethods = head[1] as usize;
                let mut methods = vec![0u8; nmethods];
                if client.read_exact(&mut methods).await.is_err() {
                    return;
                }
                if expect_auth.is_some() {
                    if client.write_all(&[0x05, 0x02]).await.is_err() {
                        return;
                    }
                    let mut auth_head = [0u8; 2];
                    if client.read_exact(&mut auth_head).await.is_err() {
                        return;
                    }
                    let ulen = auth_head[1] as usize;
                    let mut user = vec![0u8; ulen];
                    if client.read_exact(&mut user).await.is_err() {
                        return;
                    }
                    let mut plen = [0u8; 1];
                    if client.read_exact(&mut plen).await.is_err() {
                        return;
                    }
                    let mut pass = vec![0u8; plen[0] as usize];
                    if client.read_exact(&mut pass).await.is_err() {
                        return;
                    }
                    let (eu, ep) = expect_auth.unwrap();
                    if user != eu.as_bytes() || pass != ep.as_bytes() {
                        let _ = client.write_all(&[0x01, 0x01]).await;
                        return;
                    }
                    if client.write_all(&[0x01, 0x00]).await.is_err() {
                        return;
                    }
                } else if client.write_all(&[0x05, 0x00]).await.is_err() {
                    return;
                }
                let mut req = [0u8; 4];
                if client.read_exact(&mut req).await.is_err() {
                    return;
                }
                let target = match req[3] {
                    0x01 => {
                        let mut ip = [0u8; 4];
                        if client.read_exact(&mut ip).await.is_err() {
                            return;
                        }
                        let mut port = [0u8; 2];
                        if client.read_exact(&mut port).await.is_err() {
                            return;
                        }
                        format!("{}.{}.{}.{}:{}", ip[0], ip[1], ip[2], ip[3], u16::from_be_bytes(port))
                    }
                    0x03 => {
                        let mut len = [0u8; 1];
                        if client.read_exact(&mut len).await.is_err() {
                            return;
                        }
                        let mut host = vec![0u8; len[0] as usize];
                        if client.read_exact(&mut host).await.is_err() {
                            return;
                        }
                        let mut port = [0u8; 2];
                        if client.read_exact(&mut port).await.is_err() {
                            return;
                        }
                        format!("{}:{}", String::from_utf8_lossy(&host), u16::from_be_bytes(port))
                    }
                    _ => return,
                };
                if fail_connect {
                    let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
                    return;
                }
                match TcpStream::connect(&target).await {
                    Ok(mut upstream) => {
                        if client
                            .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                            .await
                            .is_err()
                        {
                            return;
                        }
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                    Err(_) => {
                        let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
                    }
                }
            });
        }
    });
    addr
}

/// HTTP CONNECT 代理：校验 Basic 认证（可选），成功回 200 后转发。
pub async fn start_http_proxy(expect_auth: Option<String>, fail: bool) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut client, _)) = listener.accept().await else { break };
            let expect_auth = expect_auth.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") && buf.len() < 8192 {
                    if client.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    buf.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                if fail {
                    let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
                    return;
                }
                if let Some(expected) = &expect_auth {
                    if !text.contains(&format!("Proxy-Authorization: Basic {expected}")) {
                        let _ = client
                            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                            .await;
                        return;
                    }
                }
                let target = text
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                match TcpStream::connect(&target).await {
                    Ok(mut upstream) => {
                        if client
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await
                            .is_err()
                        {
                            return;
                        }
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                    Err(_) => {
                        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                    }
                }
            });
        }
    });
    addr
}
