use super::*;

// ---------- Telnet ----------

#[test]
pub(super) fn telnet_proto_branches() {
    // negotiation_reply 全组合
    assert_eq!(negotiation_reply(WILL, OPT_ECHO), vec![IAC, DO, OPT_ECHO]);
    assert_eq!(negotiation_reply(WILL, 99), vec![IAC, DONT, 99]);
    assert_eq!(negotiation_reply(DO, OPT_BINARY), vec![IAC, WILL, OPT_BINARY]);
    assert_eq!(negotiation_reply(DO, 99), vec![IAC, WONT, 99]);
    assert!(negotiation_reply(WONT, OPT_ECHO).is_empty());
    assert!(negotiation_reply(DONT, OPT_ECHO).is_empty());

    // naws 255 双写
    assert_eq!(
        naws_bytes(255, 24),
        vec![IAC, SB, OPT_WINDOW_SIZE, 0, 255, 255, 0, 24, IAC, SE]
    );
    // ttype
    let bytes = ttype_is_bytes("xterm");
    assert_eq!(&bytes[..4], &[IAC, SB, OPT_TERMINAL_TYPE, 0]);
    assert_eq!(&bytes[bytes.len() - 2..], &[IAC, SE]);

    // IacFilter：TTYPE SEND 回 IS、跨包子协商、未知命令丢弃、不完整尾巴
    let mut f = IacFilter::default();
    f.terminal_type = "vt100".into();
    let (data, replies) = f.feed(&[IAC, SB, OPT_TERMINAL_TYPE, 1, IAC, SE]);
    assert!(data.is_empty());
    assert_eq!(replies, ttype_is_bytes("vt100"));
    // 子协商跨包 + 内含 IAC IAC
    let (data, _) = f.feed(&[b'a', IAC, SB, OPT_TERMINAL_TYPE]);
    assert_eq!(data, b"a");
    let (data, replies) = f.feed(&[1, IAC, IAC, IAC, SE, b'b']);
    assert_eq!(data, b"b");
    assert!(replies.is_empty() || replies == ttype_is_bytes("vt100"));
    // 未知 2 字节命令
    let (data, _) = f.feed(&[IAC, 241, b'x']);
    assert_eq!(data, b"x");
    // 不完整协商尾巴跨包
    let (data, _) = f.feed(&[b'y', IAC]);
    assert_eq!(data, b"y");
    let (data, replies) = f.feed(&[WILL, OPT_SUPPRESS_GO_AHEAD]);
    assert!(data.is_empty());
    assert_eq!(replies, vec![IAC, DO, OPT_SUPPRESS_GO_AHEAD]);

    // filter_iac 无状态
    let (data, replies) = filter_iac(&[IAC, DO, OPT_WINDOW_SIZE, b'z']);
    assert_eq!(data, b"z");
    assert!(replies.len() > 3);
    assert_eq!(escape_iac(&[1, 255, 2]), vec![1, 255, 255, 2]);
}

#[test]
pub(super) fn telnet_params_branches() {
    let mut p = TelnetParams { host: "127.0.0.1".into(), ..Default::default() };
    assert!(p.validate().is_ok());
    p.host = "".into();
    assert!(p.validate().is_err());
    p.host = "a b".into();
    assert!(p.validate().is_err());
    p.host = "h".into();
    p.port = 0;
    assert!(p.validate().is_err());
    p.port = 23;
    p.cols = 0;
    assert!(p.validate().is_err());
    p.cols = 80;
    p.rows = 0;
    assert!(p.validate().is_err());
    p.rows = 24;
    p.line_ending = "bogus".into();
    assert!(p.validate().is_err());
    for (mode, bytes) in [
        ("crlf", &b"\r\n"[..]), ("cr", b"\r"), ("lf", b"\n"),
        ("none", b""), ("无", b""), ("", b""), ("CRLF", b"\r\n"),
    ] {
        p.line_ending = mode.into();
        assert_eq!(p.line_ending_bytes(), bytes, "{mode}");
    }
    // serde 默认值
    let p: TelnetParams = serde_json::from_str("{\"host\":\"h\"}").unwrap();
    assert_eq!(p.port, 23);
    assert_eq!(p.cols, 80);
}

#[tokio::test]
pub(super) async fn telnet_connection_flow() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // 先发纯协商包，再发数据
        sock.write_all(&[IAC, WILL, OPT_ECHO]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        sock.write_all(b"welcome").await.unwrap();
        let mut buf = [0u8; 256];
        let mut got = Vec::new();
        while got.len() < 20 {
            match tokio::time::timeout(Duration::from_secs(3), sock.read(&mut buf)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => got.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        got
    });
    let params = TelnetParams {
        host: "127.0.0.1".into(),
        port: addr.port(),
        connect_timeout_secs: 3,
        ..Default::default()
    };
    let mut conn = TelnetConnection::connect(&params).await.unwrap();
    let data = conn.recv().await.unwrap().unwrap();
    assert_eq!(data, b"welcome");
    conn.send_line("hello").await.unwrap();
    conn.resize(120, 40).await.unwrap();
    conn.send(&[0xFF, b'x']).await.unwrap();
    drop(conn);
    let got = server.await.unwrap();
    let text = String::from_utf8_lossy(&got);
    assert!(text.contains("hello\r\n"), "{got:?}");
    assert!(got.windows(3).any(|w| w == [IAC, DO, OPT_ECHO]));
    assert!(got.windows(3).any(|w| w == [IAC, SB, OPT_WINDOW_SIZE]));
    assert!(got.windows(2).any(|w| w == [255, 255]));

    // 连接拒绝 / 参数无效
    let bad = TelnetParams { host: "127.0.0.1".into(), port: 1, connect_timeout_secs: 2, ..Default::default() };
    assert!(TelnetConnection::connect(&bad).await.is_err());
    let bad = TelnetParams { host: "".into(), ..Default::default() };
    assert!(TelnetConnection::connect(&bad).await.is_err());
}

#[tokio::test]
pub(super) async fn telnet_session_flow() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = temp_dir("telnet-session");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        sock.write_all(&[IAC, DO, OPT_WINDOW_SIZE]).await.unwrap();
        sock.write_all(b"login: ").await.unwrap();
        let mut buf = [0u8; 256];
        let mut got = Vec::new();
        // 读到 admin 后发 password 提示，读到 s3cret 后发 welcome 并关闭
        let mut stage = 0;
        loop {
            match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => {
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    if stage == 0 && text.contains("admin") {
                        stage = 1;
                        sock.write_all(b"password: ").await.unwrap();
                    } else if stage == 1 && text.contains("s3cret") {
                        stage = 2;
                        sock.write_all(b"welcome shell\r\n").await.unwrap();
                    }
                }
                _ => break,
            }
            if stage == 2 && got.windows(2).any(|w| w == [IAC, 241]) {
                break;
            }
        }
        got
    });
    let received = Arc::new(Mutex::new(Vec::<u8>::new()));
    let closed = Arc::new(Mutex::new(None::<String>));
    let (r2, c2) = (received.clone(), closed.clone());
    let log = SessionLog::open(dir.join("session.log"), 0, vec!["s3cret".into()]);
    let params = TelnetParams {
        host: "127.0.0.1".into(),
        port: addr.port(),
        connect_timeout_secs: 3,
        keepalive_secs: 1,
        ..Default::default()
    };
    let session = TelnetSession::open(
        params,
        Arc::new(move |data| r2.lock().unwrap().extend_from_slice(&data)),
        Arc::new(move |reason| *c2.lock().unwrap() = Some(reason)),
        vec![
            AutoLoginStep { expect: "login:".into(), send: "admin".into(), secret: false },
            AutoLoginStep { expect: "password:".into(), send: "s3cret".into(), secret: true },
        ],
        Some(log),
    )
    .await
    .unwrap();
    wait_until(|| String::from_utf8_lossy(&received.lock().unwrap()).contains("welcome")).await;
    let (done, failed) = session.auto_login_status();
    assert!(done && failed.is_none());
    let _ = session.write_raw(b"show run\r\n").await;
    session.resize(100, 30).await.unwrap();
    session.cancel_auto_login();
    assert!(!session.is_closed());
    // 等 keepalive NOP 到达服务端后关闭
    tokio::time::sleep(Duration::from_millis(1200)).await;
    session.close().await;
    assert!(session.is_closed());
    assert!(session.write_raw(b"x").await.is_err());
    let got = server.await.unwrap();
    assert!(got.windows(2).any(|w| w == [IAC, 241]), "应有 keepalive NOP: {got:?}");
    wait_until(|| closed.lock().unwrap().is_some()).await;
    // 日志脱敏
    let text = std::fs::read_to_string(dir.join("session.log")).unwrap();
    assert!(!text.contains("s3cret"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
pub(super) async fn telnet_session_server_close() {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        sock.write_all(b"bye").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    });
    let closed = Arc::new(Mutex::new(None::<String>));
    let c2 = closed.clone();
    let params = TelnetParams {
        host: "127.0.0.1".into(),
        port: addr.port(),
        connect_timeout_secs: 3,
        ..Default::default()
    };
    let session = TelnetSession::open(
        params,
        Arc::new(|_| {}),
        Arc::new(move |reason| *c2.lock().unwrap() = Some(reason)),
        vec![],
        None,
    )
    .await
    .unwrap();
    wait_until(|| closed.lock().unwrap().is_some()).await;
    assert!(closed.lock().unwrap().as_deref().unwrap().contains("服务端关闭"));
    assert!(session.is_closed());
    assert_eq!(session.auto_login_status(), (true, None));
}

// ---------- AutoLogin / SessionLog / hex ----------

#[test]
pub(super) fn auto_login_branches() {
    // 空步骤直接 done
    let mut login = AutoLogin::new(vec![]);
    assert!(login.done);
    assert!(login.feed(b"login:").is_none());
    assert!(login.pending_expect().is_none());
    assert!(login.secrets().is_empty());

    let mut login = AutoLogin::new(vec![
        AutoLoginStep { expect: "login:".into(), send: "admin".into(), secret: false },
        AutoLoginStep { expect: "password:".into(), send: "pw".into(), secret: true },
    ]);
    assert_eq!(login.pending_expect(), Some("login:"));
    assert_eq!(login.secrets(), vec!["pw"]);
    assert!(login.feed(b"banner without prompt").is_none());
    // 跨包拼提示
    assert!(login.feed(b"log").is_none());
    assert_eq!(login.feed(b"in: ").unwrap().0, "admin");
    // 失败关键词
    assert!(login.feed(b"Login incorrect").is_none());
    assert!(login.failed.is_some());
    assert!(login.feed(b"password:").is_none());

    // cancel
    let mut login = AutoLogin::new(vec![AutoLoginStep {
        expect: "login:".into(),
        send: "a".into(),
        secret: false,
    }]);
    login.cancel();
    assert!(login.done);
    assert!(login.feed(b"login:").is_none());

    // buffer 截断（>8192）
    let mut login = AutoLogin::new(vec![AutoLoginStep {
        expect: "login:".into(),
        send: "a".into(),
        secret: false,
    }]);
    let big = vec![b'x'; 9000];
    assert!(login.feed(&big).is_none());
    assert_eq!(login.feed(b"login:").unwrap().0, "a");
}

#[test]
pub(super) fn session_log_branches() {
    let dir = temp_dir("session-log");
    // 轮转：max_bytes 小，写超后生成 .log.1
    let path = dir.join("s.log");
    let mut log = SessionLog::open(path.clone(), 200, vec!["secret".into(), "".into()]);
    for i in 0..30 {
        log.record("RX", format!("line {i} secret data padding padding").as_bytes());
    }
    drop(log);
    assert!(dir.join("s.log.1").exists());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("secret"));

    // 空数据行
    let path2 = dir.join("empty.log");
    let mut log = SessionLog::open(path2.clone(), 0, vec![]);
    log.record("TX", b"");
    log.record("TX", b"multi\nline\n");
    drop(log);
    let text = std::fs::read_to_string(&path2).unwrap();
    assert!(text.contains("<0 bytes>"));
    assert!(text.contains("multi") && text.contains("line"));

    // 打开失败缓冲 + set_path 补写：父路径是文件时 create_dir_all 失败、open 失败
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let bad_path = blocker.join("s.log");
    let mut log = SessionLog::open(bad_path, 0, vec![]);
    assert!(log.last_error.is_some());
    log.record("RX", b"buffered-line");
    let good_path = dir.join("good.log");
    log.set_path(good_path.clone());
    assert!(log.last_error.is_none());
    drop(log);
    let text = std::fs::read_to_string(&good_path).unwrap();
    assert!(text.contains("buffered-line"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
pub(super) fn hex_branches() {
    assert_eq!(parse_hex("01 02 ff").unwrap(), vec![1, 2, 255]);
    assert_eq!(parse_hex("0x0102").unwrap(), vec![1, 2]);
    assert_eq!(parse_hex("01,02").unwrap(), vec![1, 2]);
    assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
    assert!(parse_hex("012").is_err());
    assert!(parse_hex("zz").is_err());
    assert_eq!(to_hex(&[1, 255, 16]), "01 FF 10");
    assert_eq!(to_hex(&[]), "");
}
