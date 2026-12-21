//! 代理本地转发：把本地监听端口经 HTTP CONNECT / SOCKS5 代理
//! 转发到目标数据库主机:端口，驱动只需连 `127.0.0.1:<本地端口>`，
//! 与 SSH 隧道（lm-ssh 本地转发）同形，应用层统一改写连接参数。
//!
//! 目标域名交给代理远端解析（SOCKS5 域名型 / HTTP CONNECT 主机名），
//! 本机不预解析，避免内网域名在本机解析失败或泄露。

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::conn_config::{ProxyConfig, ProxyMode};
use crate::{DbError, Result};

/// 运行中的代理转发句柄：drop 或 stop 即停监听（已建立的连接
/// 随各自任务自然结束）。
pub struct ProxyForwardHandle {
    local_addr: SocketAddr,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ProxyForwardHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn stop(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for ProxyForwardHandle {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// 启动代理转发：监听 127.0.0.1 随机端口，每个连接经代理连
/// `target_host:target_port` 后双向中继。
pub async fn start_proxy_forward(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<ProxyForwardHandle> {
    if target_host.trim().is_empty() || target_port == 0 {
        return Err(DbError::Connection("代理转发目标主机/端口无效".to_string()));
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| DbError::Connection(format!("代理转发本地监听失败: {e}")))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| DbError::Connection(format!("代理转发本地地址失败: {e}")))?;
    let proxy = proxy.clone();
    let target_host = target_host.to_string();
    let task = tokio::spawn(async move {
        loop {
            let (mut client, _) = match listener.accept().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let proxy = proxy.clone();
            let target_host = target_host.clone();
            tokio::spawn(async move {
                match connect_via_proxy(&proxy, &target_host, target_port).await {
                    Ok((mut upstream, leftover)) => {
                        if !leftover.is_empty() && client.write_all(&leftover).await.is_err() {
                            return;
                        }
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                    Err(_) => {
                        // 代理连接失败：直接关本地连接，驱动得到连接
                        // 中断错误；具体代理错误在建转发时已由
                        // probe_proxy_forward 预检并如实返回。
                        let _ = client.shutdown().await;
                    }
                }
            });
        }
    });
    Ok(ProxyForwardHandle {
        local_addr,
        task: Some(task),
    })
}

/// 预检代理可达且能连通目标（建转发前调用，失败如实报错，
/// 不让驱动连上本地端口后才得到含糊中断）。预检连接随即关闭，
/// 数据库服务端会看到一次空连接（正常现象）。
pub async fn probe_proxy(proxy: &ProxyConfig, target_host: &str, target_port: u16) -> Result<()> {
    let (mut stream, _) = connect_via_proxy(proxy, target_host, target_port).await?;
    let _ = stream.shutdown().await;
    Ok(())
}

fn proxy_err(e: impl std::fmt::Display) -> DbError {
    DbError::Connection(format!("代理连接失败: {e}"))
}

/// 经代理建立到目标的 TCP 连接，返回连接与握手后多读的字节
/// （HTTP CONNECT 响应头之后可能粘连目标端先发的数据，如
/// MySQL/SSH 横幅，必须先回放给本地客户端）。
async fn connect_via_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<(TcpStream, Vec<u8>)> {
    let fut = async {
        let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
            .await
            .map_err(|e| proxy_err(format!("连代理 {}:{} 失败: {e}", proxy.host, proxy.port)))?;
        let leftover = match proxy.mode {
            ProxyMode::Socks5 => {
                socks5_handshake(&mut stream, proxy, target_host, target_port).await?;
                Vec::new()
            }
            ProxyMode::Http => http_connect(&mut stream, proxy, target_host, target_port).await?,
        };
        Ok::<_, DbError>((stream, leftover))
    };
    match tokio::time::timeout(proxy.timeout.max(Duration::from_millis(100)), fut).await {
        Ok(result) => result,
        Err(_) => Err(proxy_err(format!(
            "经代理连 {target_host}:{target_port} 超时（{} 秒，检查代理地址/账号与目标可达性）",
            proxy.timeout.as_secs()
        ))),
    }
}

async fn socks5_handshake(
    stream: &mut TcpStream,
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<()> {
    let has_auth = proxy.username.is_some();
    // 问候：版本 5，方法 无认证(0) / 用户名密码(2)
    let greeting: &[u8] = if has_auth {
        &[5, 2, 0, 2]
    } else {
        &[5, 1, 0]
    };
    stream.write_all(greeting).await.map_err(proxy_err)?;
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await.map_err(proxy_err)?;
    if head[0] != 5 {
        return Err(proxy_err(format!("SOCKS5 代理回复版本异常: {}", head[0])));
    }
    match head[1] {
        0 => {}
        2 => {
            let user = proxy.username.as_deref().unwrap_or_default();
            let pass = proxy.password.as_deref().unwrap_or_default();
            if user.len() > 255 || pass.len() > 255 {
                return Err(proxy_err("SOCKS5 账号/密码过长（上限 255 字节）"));
            }
            let mut auth = vec![1u8, user.len() as u8];
            auth.extend_from_slice(user.as_bytes());
            auth.push(pass.len() as u8);
            auth.extend_from_slice(pass.as_bytes());
            stream.write_all(&auth).await.map_err(proxy_err)?;
            let mut reply = [0u8; 2];
            stream.read_exact(&mut reply).await.map_err(proxy_err)?;
            if reply[1] != 0 {
                return Err(proxy_err("SOCKS5 代理认证失败（检查代理账号/密码）"));
            }
        }
        0xff => return Err(proxy_err("SOCKS5 代理不接受无认证/用户名密码认证方式")),
        other => return Err(proxy_err(format!("SOCKS5 代理选了不支持的认证方式: {other}"))),
    }
    // CONNECT 请求：域名型地址（远端解析），IPv4 字面量用 IPv4 型
    let mut req = vec![5u8, 1, 0];
    if let Ok(ip) = target_host.parse::<std::net::Ipv4Addr>() {
        req.push(1);
        req.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = target_host.parse::<std::net::Ipv6Addr>() {
        req.push(4);
        req.extend_from_slice(&ip.octets());
    } else {
        if target_host.len() > 255 {
            return Err(proxy_err("目标主机名过长（SOCKS5 上限 255 字节）"));
        }
        req.push(3);
        req.push(target_host.len() as u8);
        req.extend_from_slice(target_host.as_bytes());
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&req).await.map_err(proxy_err)?;
    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply).await.map_err(proxy_err)?;
    if reply[0] != 5 {
        return Err(proxy_err("SOCKS5 代理 CONNECT 回复版本异常"));
    }
    if reply[1] != 0 {
        let why = match reply[1] {
            1 => "代理内部错误",
            2 => "代理规则不允许该连接",
            3 => "目标网络不可达",
            4 => "目标主机不可达",
            5 => "目标拒绝连接",
            6 => "TTL 过期",
            7 => "代理不支持 CONNECT",
            8 => "地址类型不支持",
            _ => "未知错误",
        };
        return Err(proxy_err(format!(
            "SOCKS5 代理连 {target_host}:{target_port} 失败: {why}（码 {}）",
            reply[1]
        )));
    }
    // 读掉绑定地址 + 端口
    let addr_len = match reply[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await.map_err(proxy_err)?;
            len[0] as usize
        }
        other => return Err(proxy_err(format!("SOCKS5 回复地址类型异常: {other}"))),
    };
    let mut rest = vec![0u8; addr_len + 2];
    stream.read_exact(&mut rest).await.map_err(proxy_err)?;
    Ok(())
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

async fn http_connect(
    stream: &mut TcpStream,
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<Vec<u8>> {
    let authority = if target_host.contains(':') && !target_host.starts_with('[') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };
    let mut req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: keep-alive\r\n"
    );
    if let Some(user) = &proxy.username {
        let pass = proxy.password.as_deref().unwrap_or_default();
        req.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64_encode(format!("{user}:{pass}").as_bytes())
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.map_err(proxy_err)?;
    // 读响应头（上限 16KiB），头后粘连字节作为 leftover 回放
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 16 * 1024 {
            return Err(proxy_err("HTTP 代理响应头过长"));
        }
        let n = stream.read(&mut chunk).await.map_err(proxy_err)?;
        if n == 0 {
            return Err(proxy_err("HTTP 代理在 CONNECT 响应前断开连接"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let header = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let status_line = header.lines().next().unwrap_or_default().to_string();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if status != 200 {
        let hint = if status == 407 {
            "（代理需要认证，检查代理账号/密码）"
        } else {
            ""
        };
        return Err(proxy_err(format!(
            "HTTP 代理 CONNECT {authority} 失败: {status_line}{hint}"
        )));
    }
    Ok(buf.split_off(header_end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn proxy(mode: ProxyMode, port: u16, user: Option<&str>, pass: Option<&str>) -> ProxyConfig {
        ProxyConfig {
            mode,
            host: "127.0.0.1".into(),
            port,
            username: user.map(str::to_string),
            password: pass.map(str::to_string),
            timeout: Duration::from_secs(5),
        }
    }

    /// 起一个回声目标服务，返回端口。
    async fn echo_server() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(_) => break,
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if stream.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        port
    }

    /// 最小 SOCKS5 代理（可选认证），转发到请求目标。
    async fn socks5_server(expect_auth: Option<(&'static str, &'static str)>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(_) => break,
                };
                tokio::spawn(async move {
                    let mut head = [0u8; 2];
                    if stream.read_exact(&mut head).await.is_err() {
                        return;
                    }
                    let mut methods = vec![0u8; head[1] as usize];
                    if stream.read_exact(&mut methods).await.is_err() {
                        return;
                    }
                    if let Some((want_user, want_pass)) = expect_auth {
                        if stream.write_all(&[5, 2]).await.is_err() {
                            return;
                        }
                        let mut auth = [0u8; 2];
                        if stream.read_exact(&mut auth).await.is_err() {
                            return;
                        }
                        let mut user = vec![0u8; auth[1] as usize];
                        if stream.read_exact(&mut user).await.is_err() {
                            return;
                        }
                        let mut plen = [0u8; 1];
                        if stream.read_exact(&mut plen).await.is_err() {
                            return;
                        }
                        let mut pass = vec![0u8; plen[0] as usize];
                        if stream.read_exact(&mut pass).await.is_err() {
                            return;
                        }
                        let ok = user == want_user.as_bytes() && pass == want_pass.as_bytes();
                        if stream.write_all(&[1, if ok { 0 } else { 1 }]).await.is_err() || !ok {
                            return;
                        }
                    } else if stream.write_all(&[5, 0]).await.is_err() {
                        return;
                    }
                    let mut req = [0u8; 4];
                    if stream.read_exact(&mut req).await.is_err() {
                        return;
                    }
                    let host = match req[3] {
                        1 => {
                            let mut ip = [0u8; 4];
                            if stream.read_exact(&mut ip).await.is_err() {
                                return;
                            }
                            std::net::Ipv4Addr::from(ip).to_string()
                        }
                        3 => {
                            let mut len = [0u8; 1];
                            if stream.read_exact(&mut len).await.is_err() {
                                return;
                            }
                            let mut name = vec![0u8; len[0] as usize];
                            if stream.read_exact(&mut name).await.is_err() {
                                return;
                            }
                            String::from_utf8_lossy(&name).to_string()
                        }
                        _ => return,
                    };
                    let mut port_bytes = [0u8; 2];
                    if stream.read_exact(&mut port_bytes).await.is_err() {
                        return;
                    }
                    let target_port = u16::from_be_bytes(port_bytes);
                    match TcpStream::connect((host.as_str(), target_port)).await {
                        Ok(mut upstream) => {
                            if stream
                                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                                .await
                                .is_err()
                            {
                                return;
                            }
                            let _ =
                                tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                        }
                        Err(_) => {
                            let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                        }
                    }
                });
            }
        });
        port
    }

    /// 最小 HTTP CONNECT 代理（可选 Basic 认证，响应后粘连发 "banner"）。
    async fn http_proxy_server(expect_auth: Option<&'static str>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(_) => break,
                };
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    let header = loop {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break String::from_utf8_lossy(&buf[..pos]).to_string();
                        }
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    };
                    if let Some(want) = expect_auth {
                        let want_line = format!("Proxy-Authorization: Basic {}", base64_encode(want.as_bytes()));
                        if !header.contains(&want_line) {
                            let _ = stream
                                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                                .await;
                            return;
                        }
                    }
                    let authority = header
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or_default()
                        .to_string();
                    match TcpStream::connect(authority.as_str()).await {
                        Ok(mut upstream) => {
                            // 响应头与目标横幅同包粘连，验 leftover 回放
                            if stream
                                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nbanner")
                                .await
                                .is_err()
                            {
                                return;
                            }
                            let _ =
                                tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                        }
                        Err(_) => {
                            let _ = stream
                                .write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn socks5_forward_with_auth_roundtrip() {
        let echo = echo_server().await;
        let socks = socks5_server(Some(("u1", "p1"))).await;
        let handle = start_proxy_forward(
            &proxy(ProxyMode::Socks5, socks, Some("u1"), Some("p1")),
            "127.0.0.1",
            echo,
        )
        .await
        .unwrap();
        let mut client = TcpStream::connect(handle.local_addr()).await.unwrap();
        client.write_all(b"ping-socks").await.unwrap();
        let mut buf = [0u8; 10];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping-socks");
        handle.stop();
    }

    #[tokio::test]
    async fn socks5_wrong_password_probe_fails() {
        let echo = echo_server().await;
        let socks = socks5_server(Some(("u1", "p1"))).await;
        let err = probe_proxy(
            &proxy(ProxyMode::Socks5, socks, Some("u1"), Some("wrong")),
            "127.0.0.1",
            echo,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("认证失败"), "{err}");
    }

    #[tokio::test]
    async fn http_connect_forward_with_auth_and_leftover() {
        let echo = echo_server().await;
        let http = http_proxy_server(Some("u2:p2")).await;
        let handle = start_proxy_forward(
            &proxy(ProxyMode::Http, http, Some("u2"), Some("p2")),
            "127.0.0.1",
            echo,
        )
        .await
        .unwrap();
        let mut client = TcpStream::connect(handle.local_addr()).await.unwrap();
        // 先收到粘连横幅（leftover 回放），再回声
        let mut banner = [0u8; 6];
        client.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"banner");
        client.write_all(b"ping-http").await.unwrap();
        let mut buf = [0u8; 9];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping-http");
        handle.stop();
    }

    #[tokio::test]
    async fn http_connect_407_probe_fails() {
        let echo = echo_server().await;
        let http = http_proxy_server(Some("u2:p2")).await;
        let err = probe_proxy(&proxy(ProxyMode::Http, http, None, None), "127.0.0.1", echo)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("407"), "{err}");
    }
}
