//! Docker daemon 代理传输：SOCKS5 / HTTP CONNECT 拨号到 TCP/TLS daemon。
//! 明文 TCP 用本地转发监听；TLS 用 bollard 自定义传输（代理拨号后
//! 以原始主机名做 SNI/证书校验，不降级、不改名）。

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 经代理拨号到 target_host:target_port，返回已建立的 TCP 流。
pub async fn dial_via_proxy(
    proxy: &DockerProxy,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> Result<tokio::net::TcpStream> {
    let mut stream = tokio::time::timeout(
        timeout,
        tokio::net::TcpStream::connect((proxy.host.as_str(), proxy.port)),
    )
    .await
    .map_err(|_| DockerError::Connect(format!("连接代理 {}:{} 超时", proxy.host, proxy.port)))?
    .map_err(|e| DockerError::Connect(format!("连接代理 {}:{} 失败: {e}", proxy.host, proxy.port)))?;
    let handshake = async {
        match proxy.kind.trim().to_ascii_lowercase().as_str() {
            "socks5" => {
                let has_auth = proxy.username.as_deref().is_some_and(|u| !u.is_empty());
                let greeting: &[u8] = if has_auth { &[5, 2, 0, 2] } else { &[5, 1, 0] };
                stream.write_all(greeting).await?;
                let mut resp = [0u8; 2];
                stream.read_exact(&mut resp).await?;
                if resp[0] != 5 || resp[1] == 0xff {
                    return Err(DockerError::Connect("SOCKS5 代理拒绝认证方式".into()));
                }
                if resp[1] == 2 {
                    let user = proxy.username.as_deref().unwrap_or("");
                    let pass = proxy.password.as_deref().unwrap_or("");
                    let mut auth = vec![1, user.len() as u8];
                    auth.extend_from_slice(user.as_bytes());
                    auth.push(pass.len() as u8);
                    auth.extend_from_slice(pass.as_bytes());
                    stream.write_all(&auth).await?;
                    let mut ar = [0u8; 2];
                    stream.read_exact(&mut ar).await?;
                    if ar[1] != 0 {
                        return Err(DockerError::Connect("SOCKS5 代理认证失败".into()));
                    }
                }
                let mut req = vec![5, 1, 0];
                if let Ok(ip) = target_host.parse::<std::net::Ipv4Addr>() {
                    req.push(1);
                    req.extend_from_slice(&ip.octets());
                } else if let Ok(ip) = target_host.parse::<std::net::Ipv6Addr>() {
                    req.push(4);
                    req.extend_from_slice(&ip.octets());
                } else {
                    req.push(3);
                    req.push(target_host.len() as u8);
                    req.extend_from_slice(target_host.as_bytes());
                }
                req.extend_from_slice(&target_port.to_be_bytes());
                stream.write_all(&req).await?;
                let mut head = [0u8; 4];
                stream.read_exact(&mut head).await?;
                if head[1] != 0 {
                    return Err(DockerError::Connect(format!(
                        "SOCKS5 代理连接目标失败（REP={}）", head[1])));
                }
                let skip = match head[3] {
                    1 => 4 + 2,
                    4 => 16 + 2,
                    3 => {
                        let mut len = [0u8; 1];
                        stream.read_exact(&mut len).await?;
                        len[0] as usize + 2
                    }
                    _ => return Err(DockerError::Connect("SOCKS5 代理响应无效".into())),
                };
                let mut rest = vec![0u8; skip];
                stream.read_exact(&mut rest).await?;
                Ok::<_, DockerError>(())
            }
            "http" => {
                let mut req = format!(
                    "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n"
                );
                if let Some(user) = proxy.username.as_deref().filter(|u| !u.is_empty()) {
                    let pass = proxy.password.as_deref().unwrap_or("");
                    req.push_str(&format!(
                        "Proxy-Authorization: Basic {}\r\n",
                        base64_encode(format!("{user}:{pass}").as_bytes())
                    ));
                }
                req.push_str("\r\n");
                stream.write_all(req.as_bytes()).await?;
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") && buf.len() < 8192 {
                    if stream.read_exact(&mut byte).await.is_err() {
                        break;
                    }
                    buf.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&buf);
                let status = text.split_whitespace().nth(1).unwrap_or("");
                if status != "200" {
                    return Err(DockerError::Connect(format!(
                        "HTTP 代理 CONNECT 失败: {}", text.lines().next().unwrap_or(""))));
                }
                Ok(())
            }
            other => Err(DockerError::InvalidParams(format!("未知代理类型: {other}"))),
        }
    };
    tokio::time::timeout(timeout, handshake)
        .await
        .map_err(|_| DockerError::Connect("代理握手超时".into()))??;
    Ok(stream)
}

pub(crate) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

/// 本地转发监听（明文 TCP daemon 经代理）：返回本地地址与任务句柄。
pub async fn start_proxy_forward(
    proxy: DockerProxy,
    target_host: String,
    target_port: u16,
    timeout: Duration,
) -> Result<(std::net::SocketAddr, tokio::task::JoinHandle<()>)> {
    // 先试拨一次，代理/目标不可达立即报错（不假装已连接）
    let probe = dial_via_proxy(&proxy, &target_host, target_port, timeout).await?;
    drop(probe);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut inbound, _)) = listener.accept().await else { break };
            let proxy = proxy.clone();
            let host = target_host.clone();
            tokio::spawn(async move {
                if let Ok(mut outbound) = dial_via_proxy(&proxy, &host, target_port, timeout).await {
                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                }
            });
        }
    });
    Ok((addr, handle))
}

// ---------- TLS + 代理：自定义传输 ----------

#[derive(Debug)]
struct NoVerify;
impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls_pki_types::CertificateDer<'_>,
        _intermediates: &[rustls_pki_types::CertificateDer<'_>],
        _server_name: &rustls_pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls_pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls_pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls_pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}

fn tls_client_config(tls: &DockerTlsParams) -> Result<rustls::ClientConfig> {
    use rustls_pki_types::pem::PemObject;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| DockerError::Connect(format!("TLS 配置失败: {e}")))?;
    let builder = if tls.verify {
        let ca_path = tls.ca_cert.as_deref().unwrap_or_default();
        let ca_pem = std::fs::read(ca_path)
            .map_err(|e| DockerError::Connect(format!("读取 CA 证书失败 {ca_path}: {e}")))?;
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls_pki_types::CertificateDer::pem_slice_iter(&ca_pem) {
            let cert = cert.map_err(|e| DockerError::Connect(format!("CA 证书解析失败: {e}")))?;
            roots.add(cert).map_err(|e| DockerError::Connect(format!("CA 证书无效: {e}")))?;
        }
        builder.with_root_certificates(roots)
    } else {
        builder.dangerous().with_custom_certificate_verifier(Arc::new(NoVerify))
    };
    let cert_path = tls.client_cert.as_deref().unwrap_or_default();
    let key_path = tls.client_key.as_deref().unwrap_or_default();
    let cert_pem = std::fs::read(cert_path)
        .map_err(|e| DockerError::Connect(format!("读取客户端证书失败 {cert_path}: {e}")))?;
    let certs: Vec<_> = rustls_pki_types::CertificateDer::pem_slice_iter(&cert_pem)
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| DockerError::Connect(format!("客户端证书解析失败: {e}")))?;
    let key_pem = std::fs::read(key_path)
        .map_err(|e| DockerError::Connect(format!("读取客户端私钥失败 {key_path}: {e}")))?;
    let key = rustls_pki_types::PrivateKeyDer::from_pem_slice(&key_pem)
        .map_err(|e| DockerError::Connect(format!("客户端私钥解析失败: {e}")))?;
    builder.with_client_auth_cert(certs, key)
        .map_err(|e| DockerError::Connect(format!("客户端证书/私钥不匹配: {e}")))
}

#[derive(Clone)]
struct ProxyTlsConnector {
    proxy: DockerProxy,
    target_host: String,
    target_port: u16,
    timeout: Duration,
    tls: Arc<rustls::ClientConfig>,
}

pub struct ProxyTlsStream(hyper_util::rt::TokioIo<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>);

impl hyper::rt::Read for ProxyTlsStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: hyper::rt::ReadBufCursor<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_read(cx, buf)
    }
}
impl hyper::rt::Write for ProxyTlsStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_shutdown(cx)
    }
    fn is_write_vectored(&self) -> bool { self.0.is_write_vectored() }
    fn poll_write_vectored(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.0).poll_write_vectored(cx, bufs)
    }
}
impl hyper_util::client::legacy::connect::Connection for ProxyTlsStream {
    fn connected(&self) -> hyper_util::client::legacy::connect::Connected {
        hyper_util::client::legacy::connect::Connected::new()
    }
}

impl tower_service::Service<hyper::Uri> for ProxyTlsConnector {
    type Response = ProxyTlsStream;
    type Error = std::io::Error;
    type Future = std::pin::Pin<Box<dyn std::future::Future<Output = std::result::Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> std::task::Poll<std::result::Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn call(&mut self, _uri: hyper::Uri) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            let stream = dial_via_proxy(&this.proxy, &this.target_host, this.target_port, this.timeout)
                .await
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::ConnectionRefused, e.to_string()))?;
            let server_name = rustls_pki_types::ServerName::try_from(this.target_host.clone())
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "TLS 服务器名无效"))?;
            let connector = tokio_rustls::TlsConnector::from(this.tls.clone());
            let tls_stream = tokio::time::timeout(this.timeout, connector.connect(server_name, stream))
                .await
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "TLS 握手超时"))?
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("TLS 握手失败: {e}")))?;
            Ok(ProxyTlsStream(hyper_util::rt::TokioIo::new(tls_stream)))
        })
    }
}

/// TLS daemon 经代理：bollard 自定义传输，SNI/校验用原始主机名。
pub fn docker_via_proxy_tls(
    proxy: &DockerProxy,
    target_host: &str,
    target_port: u16,
    tls: &DockerTlsParams,
    timeout_secs: u64,
) -> Result<Docker> {
    let connector = ProxyTlsConnector {
        proxy: proxy.clone(),
        target_host: target_host.to_string(),
        target_port,
        timeout: Duration::from_secs(timeout_secs.max(1)),
        tls: Arc::new(tls_client_config(tls)?),
    };
    let mut builder = hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new());
    builder.pool_max_idle_per_host(0);
    let client = Arc::new(builder.build(connector));
    Docker::connect_with_custom_transport(
        move |req: bollard::BollardRequest| {
            let client = client.clone();
            Box::pin(async move {
                client.request(req).await.map_err(bollard::errors::Error::from)
            })
        },
        Some(format!("https://{target_host}:{target_port}")),
        timeout_secs,
        API_DEFAULT_VERSION,
    )
    .map_err(|e| DockerError::Connect(e.to_string()))
}
