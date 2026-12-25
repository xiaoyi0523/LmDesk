use super::*;

// ---------------------------------------------------------------------------
// 连接分支 / 代理 / compose CLI
// ---------------------------------------------------------------------------

pub(super) fn write_cert_files(dir: &Path) -> (String, String, String, String) {
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let key2 = dir.join("key2.pem");
    std::fs::write(&ca, TEST_CERT_PEM).unwrap();
    std::fs::write(&cert, TEST_CERT_PEM).unwrap();
    std::fs::write(&key, TEST_KEY_PEM).unwrap();
    std::fs::write(&key2, TEST_KEY2_PEM).unwrap();
    (
        ca.to_string_lossy().into_owned(),
        cert.to_string_lossy().into_owned(),
        key.to_string_lossy().into_owned(),
        key2.to_string_lossy().into_owned(),
    )
}

#[tokio::test]
pub(super) async fn cov_connect_branches() {
    // Unix socket mock（Windows 无 UnixListener，跳过该段）
    let dir = tmp_dir("unix");
    #[cfg(unix)]
    {
    // macOS unix socket 路径上限 104 字节，临时目录太长会 bind 失败，用 /tmp 短路径
    let sock = std::path::PathBuf::from(format!("/tmp/lmd-{}-{}.sock", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() % 1_000_000).unwrap_or(0)));
    let _ = std::fs::remove_file(&sock);
    let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                );
            });
        }
    });
    let params = DockerParams {
        endpoint: DockerEndpoint::UnixSocket { path: sock.to_string_lossy().into_owned() },
        timeout_secs: 5,
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    }
    // Tcp 无端口默认 2375（本机无 daemon → ping 失败）
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: "127.0.0.1".into() },
        timeout_secs: 2,
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // https:// 前缀剥离 + TLS 直连（明文 mock 握手失败）
    let addr = spawn_mock(MockCfg::default());
    let (ca, cert, key, key2) = write_cert_files(&dir);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: format!("https://{addr}") },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: Some(ca.clone()),
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: true,
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // TLS 构建失败：证书文件是垃圾（validate 先拦 PEM 标记，用带标记的垃圾）
    let bad = dir.join("bad.pem");
    std::fs::write(&bad, "-----BEGIN CERTIFICATE-----\nnot-base64!!!\n-----END CERTIFICATE-----\n").unwrap();
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: Some(bad.to_string_lossy().into_owned()),
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: true,
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // 代理 bypass 直连
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 5,
        proxy: Some(DockerProxy {
            kind: "socks5".into(),
            host: "127.0.0.1".into(),
            port: 1,
            no_proxy: "127.0.0.1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    // TLS + 代理（verify=false）：连接构建成功，ping 经代理 TLS 到明文 mock 失败
    let (proxy_port, _target) = spawn_socks5_proxy(SocksMode::NoAuth);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: None,
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: false,
        }),
        proxy: Some(DockerProxy {
            kind: "socks5".into(),
            host: "127.0.0.1".into(),
            port: proxy_port,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // tls_client_config 错误分支（经 docker_via_proxy_tls 触发）
    let proxy = DockerProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_port,
        ..Default::default()
    };
    for tls in [
        DockerTlsParams { ca_cert: Some("/tmp/lmdesk-no-ca.pem".into()), client_cert: Some(cert.clone()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(bad.to_string_lossy().into_owned()), client_cert: Some(cert.clone()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some("/tmp/lmdesk-no-cert.pem".into()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(bad.to_string_lossy().into_owned()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some("/tmp/lmdesk-no-key.pem".into()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some(bad.to_string_lossy().into_owned()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some(key2.clone()), verify: true },
    ] {
        assert!(
            crate::proxy::docker_via_proxy_tls(&proxy, "127.0.0.1", 2376, &tls, 3).is_err(),
            "{tls:?}"
        );
    }
    // 明文经 SOCKS5 代理转发连 mock
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 5,
        proxy: Some(proxy.clone()),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    // 明文经 HTTP 代理转发
    let http_proxy_port = spawn_http_proxy(HttpProxyMode::Ok);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 5,
        proxy: Some(DockerProxy {
            kind: "http".into(),
            host: "127.0.0.1".into(),
            port: http_proxy_port,
            username: Some("u".into()),
            password: Some("p".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SocksMode {
    NoAuth,
    Auth,
    AuthFail,
    Reject,
    RepFail,
    BadAtyp,
    Silent,
}

pub(super) fn spawn_socks5_proxy(mode: SocksMode) -> (u16, StdArc<StdMutex<Option<(u8, String, u16)>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let target = StdArc::new(StdMutex::new(None));
    let target2 = target.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let target = target2.clone();
            std::thread::spawn(move || {
                if mode == SocksMode::Silent {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    return;
                }
                let mut head = [0u8; 2];
                if stream.read_exact(&mut head).is_err() {
                    return;
                }
                let nmethods = head[1] as usize;
                let mut methods = vec![0u8; nmethods];
                if stream.read_exact(&mut methods).is_err() {
                    return;
                }
                match mode {
                    SocksMode::Reject => {
                        let _ = stream.write_all(&[5, 0xff]);
                        return;
                    }
                    SocksMode::Auth | SocksMode::AuthFail => {
                        let _ = stream.write_all(&[5, 2]);
                        let mut auth_head = [0u8; 2];
                        if stream.read_exact(&mut auth_head).is_err() {
                            return;
                        }
                        let mut user = vec![0u8; auth_head[1] as usize];
                        let _ = stream.read_exact(&mut user);
                        let mut plen = [0u8; 1];
                        let _ = stream.read_exact(&mut plen);
                        let mut pass = vec![0u8; plen[0] as usize];
                        let _ = stream.read_exact(&mut pass);
                        let ok = mode == SocksMode::Auth && user == b"u" && pass == b"p";
                        let _ = stream.write_all(&[1, if ok { 0 } else { 1 }]);
                        if !ok {
                            return;
                        }
                    }
                    _ => {
                        let _ = stream.write_all(&[5, 0]);
                    }
                }
                let mut req = [0u8; 4];
                if stream.read_exact(&mut req).is_err() {
                    return;
                }
                let atyp = req[3];
                let host = match atyp {
                    1 => {
                        let mut ip = [0u8; 4];
                        let _ = stream.read_exact(&mut ip);
                        std::net::Ipv4Addr::from(ip).to_string()
                    }
                    4 => {
                        let mut ip = [0u8; 16];
                        let _ = stream.read_exact(&mut ip);
                        std::net::Ipv6Addr::from(ip).to_string()
                    }
                    3 => {
                        let mut len = [0u8; 1];
                        let _ = stream.read_exact(&mut len);
                        let mut name = vec![0u8; len[0] as usize];
                        let _ = stream.read_exact(&mut name);
                        String::from_utf8_lossy(&name).into_owned()
                    }
                    _ => String::new(),
                };
                let mut port_bytes = [0u8; 2];
                let _ = stream.read_exact(&mut port_bytes);
                let target_port = u16::from_be_bytes(port_bytes);
                *target.lock().unwrap() = Some((atyp, host.clone(), target_port));
                match mode {
                    SocksMode::RepFail => {
                        let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
                        return;
                    }
                    SocksMode::BadAtyp => {
                        let _ = stream.write_all(&[5, 0, 0, 9]);
                        return;
                    }
                    _ => {}
                }
                // 连真实目标并双向转发；域名目标按 127.0.0.1 处理（测试用）
                let connect_host = if atyp == 3 { "127.0.0.1".to_string() } else { host };
                let Ok(mut upstream) = std::net::TcpStream::connect((connect_host.as_str(), target_port)) else {
                    let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
                    return;
                };
                let _ = stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
                let mut a = stream.try_clone().unwrap();
                let mut b = upstream.try_clone().unwrap();
                let t = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut a, &mut b);
                    let _ = b.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut upstream, &mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = t.join();
            });
        }
    });
    (port, target)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum HttpProxyMode {
    Ok,
    Fail,
}

pub(super) fn spawn_http_proxy(mode: HttpProxyMode) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") && buf.len() < 8192 {
                    match stream.read(&mut byte) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => buf.push(byte[0]),
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                if mode == HttpProxyMode::Fail {
                    let _ = stream.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
                    return;
                }
                let target = text
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                let Ok(mut upstream) = std::net::TcpStream::connect(&target) else {
                    let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
                    return;
                };
                let _ = stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                let mut a = stream.try_clone().unwrap();
                let mut b = upstream.try_clone().unwrap();
                let t = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut a, &mut b);
                    let _ = b.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut upstream, &mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = t.join();
            });
        }
    });
    port
}

pub(super) fn echo_server() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                if let Ok(n) = stream.read(&mut buf) {
                    let _ = stream.write_all(&buf[..n]);
                }
            });
        }
    });
    port
}

#[tokio::test]
pub(super) async fn cov_proxy_dial() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let echo = echo_server();
    let timeout = Duration::from_secs(3);
    // socks5 无认证 + IPv4 目标
    let (port, target) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    let mut stream = dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 1);
    // 域名目标
    let mut stream = dial_via_proxy(&proxy, "localhost", echo, timeout).await.unwrap();
    stream.write_all(b"pong").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 3);
    // IPv6 目标（连不上也应先发 atyp=4；echo 只听 v4，预期失败但记录 atyp）
    let _ = dial_via_proxy(&proxy, "::1", echo, timeout).await;
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 4);
    // 认证成功/失败/拒绝/REP 失败/坏 atyp
    let (port, _) = spawn_socks5_proxy(SocksMode::Auth);
    let proxy = DockerProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port,
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_ok());
    let (port, _) = spawn_socks5_proxy(SocksMode::AuthFail);
    let proxy = DockerProxy { port, ..proxy.clone() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    for mode in [SocksMode::Reject, SocksMode::RepFail, SocksMode::BadAtyp] {
        let (port, _) = spawn_socks5_proxy(mode);
        let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
        assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    }
    // 握手超时
    let (port, _) = spawn_socks5_proxy(SocksMode::Silent);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, Duration::from_millis(300)).await.is_err());
    // 代理不可达 / 未知类型
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port: 1, ..Default::default() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    let (port, _) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "weird".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    assert!(matches!(
        dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await,
        Err(DockerError::InvalidParams(_))
    ));
    // http CONNECT 成功（带认证）/失败
    let port = spawn_http_proxy(HttpProxyMode::Ok);
    let proxy = DockerProxy {
        kind: "http".into(),
        host: "127.0.0.1".into(),
        port,
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    let mut stream = dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    let port = spawn_http_proxy(HttpProxyMode::Fail);
    let proxy = DockerProxy { port, ..proxy.clone() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    // start_proxy_forward
    let (port, _) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    let (local, handle) = start_proxy_forward(proxy, "127.0.0.1".into(), echo, timeout).await.unwrap();
    let mut stream = tokio::net::TcpStream::connect(local).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    handle.abort();
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port: 1, ..Default::default() };
    assert!(start_proxy_forward(proxy, "127.0.0.1".into(), echo, timeout).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
pub(super) async fn cov_compose_cli() {
    let _guard = crate::PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmp_dir("compose-cli");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let script = r#"#!/bin/sh
# 假 docker CLI：按参数模拟 compose 与资源清单
args="$*"
case "$args" in
  *"ps -aq"*)
    [ -f "$FAKE_STATE/containers" ] && cat "$FAKE_STATE/containers"
    exit 0;;
  *"network ls"*)
    [ -f "$FAKE_STATE/networks" ] && cat "$FAKE_STATE/networks"
    exit 0;;
  *"volume ls"*)
    [ -f "$FAKE_STATE/volumes" ] && cat "$FAKE_STATE/volumes"
    exit 0;;
  *"rm -f"*|*"network rm"*|*"volume rm"*)
    echo removed
    exit 0;;
esac
if [ -n "$FAKE_FAIL" ]; then
  echo "compose failed" >&2
  exit 3
fi
case "$args" in
  *"config --services"*)
    printf "web\ndb\n"
    ;;
  *" up"*)
    echo "newcontainer" > "$FAKE_STATE/containers"
    echo "newnetwork" > "$FAKE_STATE/networks"
    echo "newvolume" > "$FAKE_STATE/volumes"
    echo "started"
    if [ -n "$FAKE_SLEEP" ]; then sleep 10; fi
    ;;
  *" down"*) echo "stopped";;
  *" ps"*) echo "web running";;
  *" logs"*) echo "log line";;
  *) echo "ok $args";;
esac
exit 0
"#;
    let docker_bin = bin.join("docker");
    std::fs::write(&docker_bin, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&docker_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let compose_file = dir.join("docker-compose.yml");
    std::fs::write(&compose_file, "services:\n  web:\n    image: nginx\n").unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{}", bin.display(), old_path));
    let mut env = std::collections::HashMap::new();
    env.insert("FAKE_STATE".to_string(), state.to_string_lossy().into_owned());
    let params = ComposeParams {
        compose_file: compose_file.to_string_lossy().into_owned(),
        env: env.clone(),
        ..Default::default()
    };
    let result = async {
        let services = compose_validate(&params).await.unwrap();
        assert_eq!(services, vec!["web", "db"]);
        let out = compose_up(&params).await.unwrap();
        assert!(out.stdout.contains("started"));
        assert_eq!(out.exit_code, Some(0));
        let out = compose_down(&params).await.unwrap();
        assert!(out.stdout.contains("stopped"));
        // 流式回调
        let lines = StdArc::new(StdMutex::new(Vec::new()));
        let lines2 = lines.clone();
        let out = run_compose_streaming(
            &params,
            ComposeAction::Ps,
            None,
            Some(StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line)))),
        )
        .await
        .unwrap();
        assert!(out.stdout.contains("web running"));
        assert!(!lines.lock().unwrap().is_empty());
        // 失败透传
        let mut fail_params = params.clone();
        fail_params.env.insert("FAKE_FAIL".into(), "1".into());
        let err = run_compose(&fail_params, ComposeAction::Up).await.unwrap_err();
        assert!(matches!(err, DockerError::Compose { code: Some(3), .. }), "{err}");
        // 取消 + 回滚新建资源
        let _ = std::fs::remove_file(state.join("containers"));
        let _ = std::fs::remove_file(state.join("networks"));
        let _ = std::fs::remove_file(state.join("volumes"));
        let mut sleep_params = params.clone();
        sleep_params.env.insert("FAKE_SLEEP".into(), "1".into());
        let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            cancel2.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let err = run_compose_cancellable(&sleep_params, ComposeAction::Up, Some(cancel))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("已取消"), "{err}");
        assert!(err.to_string().contains("已删除"), "{err}");
        // 取消但不回滚
        let mut no_rollback = sleep_params.clone();
        no_rollback.rollback_on_cancel = false;
        let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
        let err = run_compose_cancellable(&no_rollback, ComposeAction::Up, Some(cancel))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("未启用回滚"), "{err}");
    }
    .await;
    std::env::set_var("PATH", old_path);
    result
}
