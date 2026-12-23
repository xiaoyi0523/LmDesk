//! lm-remote 补测：PTY 冒充串口、Telnet 长会话、编码/参数/脚本纯函数分支。

use lm_remote::charset::{Charset, CHARSET_NAMES};
use lm_remote::sessions::{parse_hex, to_hex, AutoLogin, AutoLoginStep, SessionLog, TelnetSession};
#[cfg(unix)]
use lm_remote::sessions::SerialSession;
use lm_remote::telnet_proto::*;
use lm_remote::*;
use std::io::Read;
#[cfg(unix)]
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lm-remote-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn wait_until<F: Fn() -> bool>(f: F) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("wait_until 超时");
}

// ---------- PTY 冒充串口 ----------

#[cfg(unix)]
struct PtyPair {
    master: std::fs::File,
    slave_path: String,
}

#[cfg(unix)]
fn open_pty() -> PtyPair {
    unsafe {
        let master_fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        assert!(master_fd >= 0, "posix_openpt 失败");
        assert_eq!(libc::grantpt(master_fd), 0);
        assert_eq!(libc::unlockpt(master_fd), 0);
        let name = libc::ptsname(master_fd);
        assert!(!name.is_null());
        let slave_path = std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned();
        use std::os::unix::io::FromRawFd;
        PtyPair {
            master: std::fs::File::from_raw_fd(master_fd),
            slave_path,
        }
    }
}

fn serial_params(path: &str) -> SerialParams {
    SerialParams {
        port_name: path.into(),
        baud_rate: 115200,
        data_bits: 8,
        stop_bits: 1,
        parity: Parity::None,
        timeout_ms: 200,
        stop_bits_x2: 2,
        flow_control: FlowControl::None,
        dtr: None,
        rts: None,
    }
}

#[cfg(unix)]
#[cfg(target_os = "linux")]
#[test]
fn serial_over_pty() {
    let mut pty = open_pty();
    let mut params = serial_params(&pty.slave_path);
    // PTY 无调制解调器信号线，DTR/RTS 在伪终端上必然失败，不在此设置
    let mut conn = SerialConnection::open(&params).unwrap();

    // 写：slave -> master
    conn.write(b"hello-serial").unwrap();
    let mut buf = [0u8; 64];
    let n = pty.master.read(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"hello-serial");

    // 读：master -> slave
    pty.master.write_all(b"reply-data").unwrap();
    pty.master.flush().unwrap();
    let mut got = Vec::new();
    for _ in 0..20 {
        let n = conn.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
        if got.len() >= 10 {
            break;
        }
    }
    assert_eq!(got, b"reply-data");

    // 读超时 Ok(0)
    let n = conn.read(&mut buf).unwrap();
    assert_eq!(n, 0);

    // DTR/RTS/signals/try_clone（PTY 上信号线可能不支持，只验证不 panic 且类型正确）
    let _ = conn.set_dtr(true);
    let _ = conn.set_rts(true);
    let _signals = conn.signals();
    let mut clone = conn.try_clone().unwrap();
    clone.write(b"via-clone").unwrap();
    let n = pty.master.read(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"via-clone");
}

#[cfg(unix)]
#[cfg(target_os = "linux")]
#[test]
fn serial_mark_space_parity_over_pty() {
    for parity in [Parity::Mark, Parity::Space] {
        let pty = open_pty();
        let mut params = serial_params(&pty.slave_path);
        params.parity = parity;
        // Linux termios CMSPAR：PTY 应接受
        let conn = SerialConnection::open(&params);
        assert!(conn.is_ok(), "{parity:?} 打开失败: {:?}", conn.err());
    }
    // 各种数据位/停止位/流控组合打开
    for (data_bits, stop_bits, flow) in [
        (5u8, 1u8, FlowControl::None),
        (6, 2, FlowControl::Software),
        (7, 1, FlowControl::Hardware),
        (8, 2, FlowControl::None),
    ] {
        let pty = open_pty();
        let mut params = serial_params(&pty.slave_path);
        params.data_bits = data_bits;
        params.stop_bits = stop_bits;
        params.stop_bits_x2 = if stop_bits == 2 { 4 } else { 2 };
        params.flow_control = flow;
        assert!(SerialConnection::open(&params).is_ok(), "{data_bits} {stop_bits} {flow:?}");
    }
}

#[cfg(unix)]
#[cfg(target_os = "linux")]
#[test]
fn serial_session_over_pty() {
    let mut pty = open_pty();
    let received = Arc::new(Mutex::new(Vec::<u8>::new()));
    let closed_reason = Arc::new(Mutex::new(None::<String>));
    let (r2, c2) = (received.clone(), closed_reason.clone());
    let session = SerialSession::open(
        serial_params(&pty.slave_path),
        Arc::new(move |data| r2.lock().unwrap().extend_from_slice(&data)),
        Arc::new(move |reason| *c2.lock().unwrap() = Some(reason)),
        vec![
            AutoLoginStep { expect: "login:".into(), send: "admin".into(), secret: false },
            AutoLoginStep { expect: "password:".into(), send: "s3cret".into(), secret: true },
        ],
        None,
    )
    .unwrap();
    assert!(!session.is_closed());

    // 自动登录：master 发提示，slave 应回 admin\r\n / s3cret\r\n
    pty.master.write_all(b"switch login: ").unwrap();
    pty.master.flush().unwrap();
    let mut buf = [0u8; 64];
    let mut got = Vec::new();
    while !String::from_utf8_lossy(&got).contains("admin") {
        let n = pty.master.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    pty.master.write_all(b"Password: ").unwrap();
    pty.master.flush().unwrap();
    let mut got = Vec::new();
    while !String::from_utf8_lossy(&got).contains("s3cret") {
        let n = pty.master.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }

    // 手动写
    session.write_raw(b"show version\r\n").unwrap();
    let mut got = Vec::new();
    while !String::from_utf8_lossy(&got).contains("show version") {
        let n = pty.master.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }

    // 信号
    let _ = session.set_signals(Some(true), Some(true));
    let _ = session.signals();
    session.cancel_auto_login();

    // 数据回调收到过提示
    assert!(String::from_utf8_lossy(&received.lock().unwrap()).contains("login:"));

    session.close();
    assert!(session.is_closed());
    assert!(session.write_raw(b"x").is_err());
    // 后台线程退出并回调关闭原因
    for _ in 0..100 {
        if closed_reason.lock().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(closed_reason.lock().unwrap().is_some());
}

#[test]
fn serial_params_matrix() {
    // Parity parse 全别名
    for (raw, want) in [
        ("", Parity::None), ("n", Parity::None), ("none", Parity::None),
        ("无校验", Parity::None), ("o", Parity::Odd), ("odd", Parity::Odd),
        ("奇校验", Parity::Odd), ("e", Parity::Even), ("even", Parity::Even),
        ("偶校验", Parity::Even), ("m", Parity::Mark), ("mark", Parity::Mark),
        ("标记", Parity::Mark), ("s", Parity::Space), ("space", Parity::Space),
        ("空格", Parity::Space),
    ] {
        assert_eq!(Parity::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(Parity::parse("bogus").is_err());
    assert_eq!(Parity::None.letter(), 'N');
    assert_eq!(Parity::Odd.letter(), 'O');
    assert_eq!(Parity::Even.letter(), 'E');
    assert_eq!(Parity::Mark.letter(), 'M');
    assert_eq!(Parity::Space.letter(), 'S');

    // FlowControl parse
    for (raw, want) in [
        ("", FlowControl::None), ("none", FlowControl::None), ("无", FlowControl::None),
        ("hardware", FlowControl::Hardware), ("rts/cts", FlowControl::Hardware),
        ("硬件", FlowControl::Hardware), ("software", FlowControl::Software),
        ("xon/xoff", FlowControl::Software), ("软件", FlowControl::Software),
    ] {
        assert_eq!(FlowControl::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(FlowControl::parse("bogus").is_err());
    assert_eq!(format!("{:?}", FlowControl::None.driver()), "None");
    assert_eq!(format!("{:?}", FlowControl::Hardware.driver()), "Hardware");
    assert_eq!(format!("{:?}", FlowControl::Software.driver()), "Software");

    // validate 分支
    let mut p = serial_params("/dev/ttyUSB0");
    assert!(p.validate().is_ok());
    p.port_name = " ".into();
    assert!(p.validate().is_err());
    p = serial_params("/dev/ttyUSB0");
    p.baud_rate = 0;
    assert!(p.validate().is_err());
    p = serial_params("/dev/ttyUSB0");
    p.data_bits = 4;
    assert!(p.validate().is_err());
    p = serial_params("/dev/ttyUSB0");
    p.stop_bits_x2 = 5;
    assert!(p.validate().is_err());
    p = serial_params("/dev/ttyUSB0");
    p.stop_bits_x2 = 3;
    #[cfg(not(target_os = "windows"))]
    assert!(p.validate().is_err());
    assert_eq!(p.summary(), "115200 8N1.5");

    // driver_settings 全映射
    for (bits, name) in [(5u8, "Five"), (6, "Six"), (7, "Seven"), (8, "Eight")] {
        let mut p = serial_params("/dev/x");
        p.data_bits = bits;
        assert_eq!(format!("{:?}", p.driver_settings().0), name);
    }
    for (parity, name) in [
        (Parity::None, "None"), (Parity::Odd, "Odd"), (Parity::Even, "Even"),
        (Parity::Mark, "Even"), (Parity::Space, "Even"),
    ] {
        let mut p = serial_params("/dev/x");
        p.parity = parity;
        assert_eq!(format!("{:?}", p.driver_settings().2), name);
    }
    let mut p = serial_params("/dev/x");
    p.stop_bits = 2;
    assert_eq!(format!("{:?}", p.driver_settings().1), "Two");

    // from_extra 形态：config 优先、camelCase、字符串数字、dtr/rts、未知停止位
    let extra = serde_json::json!({
        "config": {"baudRate": "9600", "dtr": true, "rts": false},
        "baud_rate": 115200
    });
    let p = SerialParams::from_extra("/dev/x", &extra).unwrap();
    assert_eq!(p.baud_rate, 9600);
    assert_eq!(p.dtr, Some(true));
    assert_eq!(p.rts, Some(false));
    let extra = serde_json::json!({"stop_bits": 2.0, "timeout_ms": "500"});
    let p = SerialParams::from_extra("/dev/x", &extra).unwrap();
    assert_eq!(p.stop_bits_x2, 4);
    assert_eq!(p.timeout_ms, 500);
    assert!(SerialParams::from_extra("/dev/x", &serde_json::json!({"stopBits": "3"})).is_err());
    assert!(SerialParams::from_extra("/dev/x", &serde_json::json!({"parity": "bogus"})).is_err());
    assert!(SerialParams::from_extra("/dev/x", &serde_json::json!({"flowControl": "bogus"})).is_err());
    assert!(SerialParams::from_extra("", &serde_json::json!({})).is_err());

    // list_serial_ports 真枚举不假设内容
    let _ = list_serial_ports().unwrap();
}

// ---------- Telnet ----------

#[test]
fn telnet_proto_branches() {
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
fn telnet_params_branches() {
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
async fn telnet_connection_flow() {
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
async fn telnet_session_flow() {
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
async fn telnet_session_server_close() {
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
fn auto_login_branches() {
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
fn session_log_branches() {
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
fn hex_branches() {
    assert_eq!(parse_hex("01 02 ff").unwrap(), vec![1, 2, 255]);
    assert_eq!(parse_hex("0x0102").unwrap(), vec![1, 2]);
    assert_eq!(parse_hex("01,02").unwrap(), vec![1, 2]);
    assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
    assert!(parse_hex("012").is_err());
    assert!(parse_hex("zz").is_err());
    assert_eq!(to_hex(&[1, 255, 16]), "01 FF 10");
    assert_eq!(to_hex(&[]), "");
}

// ---------- charset ----------

#[test]
fn charset_branches() {
    assert_eq!(CHARSET_NAMES.len(), 6);
    for (raw, want) in [
        ("utf-8", Charset::Utf8), ("UTF8", Charset::Utf8), ("auto", Charset::Utf8),
        ("自动", Charset::Utf8), ("gbk", Charset::Gbk), ("gb2312", Charset::Gb2312),
        ("euc-cn", Charset::Gb2312), ("gb18030", Charset::Gb18030),
        ("iso-8859-1", Charset::Iso8859_1), ("latin-1", Charset::Iso8859_1),
        ("ascii", Charset::Ascii), ("us-ascii", Charset::Ascii),
    ] {
        assert_eq!(Charset::parse(raw), Some(want), "{raw}");
        assert_eq!(Charset::parse(want.name()), Some(want));
    }
    assert_eq!(Charset::parse("shift_jis"), None);

    // 全编码往返 + 不可表示替换
    for cs in [Charset::Utf8, Charset::Gbk, Charset::Gb2312, Charset::Gb18030] {
        let bytes = cs.encode("中文 abc");
        assert_eq!(cs.decode(&bytes), "中文 abc", "{cs:?}");
        let mut dec = cs.decoder();
        assert_eq!(dec.charset(), cs);
        let mut out = String::new();
        for b in &bytes {
            out.push_str(&dec.decode_chunk(&[*b]));
        }
        out.push_str(&dec.finish());
        assert_eq!(out, "中文 abc", "{cs:?}");
    }
    assert_eq!(Charset::Utf8.encode("😀"), "😀".as_bytes());
    assert_eq!(Charset::Gbk.encode("😀"), b"?");
    assert_eq!(Charset::Iso8859_1.encode("é中"), vec![0xE9, b'?']);
    assert_eq!(Charset::Ascii.encode("é"), b"?");
    assert_eq!(Charset::Iso8859_1.decode(&[0xE9]), "é");
    assert_eq!(Charset::Ascii.decode(&[0xE9]), "\u{FFFD}");
    // 残缺 UTF-8 finish 出替换符
    let mut dec = Charset::Utf8.decoder();
    let _ = dec.decode_chunk(&[0xE4, 0xB8]);
    assert!(dec.finish().contains('\u{FFFD}'));
}

// ---------- local_terminal ----------

#[test]
fn local_terminal_branches() {
    use lm_remote::local_terminal::*;
    // split_shell_command 引号/转义
    assert_eq!(split_shell_command("'/opt/my shell/sh' -l"), vec!["/opt/my shell/sh", "-l"]);
    assert_eq!(split_shell_command("/bin/sh -c \"echo a b\""), vec!["/bin/sh", "-c", "echo a b"]);
    assert_eq!(split_shell_command(""), Vec::<String>::new());
    assert_eq!(split_shell_command("''"), vec![""]);
    #[cfg(not(windows))]
    {
        assert_eq!(split_shell_command("/opt/my\\ shell/sh"), vec!["/opt/my shell/sh"]);
        assert_eq!(split_shell_command("\"a\\\"b\""), vec!["a\"b"]);
    }
    // shell_program_exists
    assert!(shell_program_exists("/bin/sh"));
    assert!(!shell_program_exists("/no/such/shell"));
    assert!(shell_program_exists("sh"));
    assert!(!shell_program_exists("lm-no-such-cmd-xyz"));
    // from_extra 顶层/cwd 别名/空白过滤
    let p = LocalTerminalParams::from_extra(
        &serde_json::json!({"cwd": "/tmp", "init_commands": "echo x"}),
        90,
        30,
    );
    assert_eq!(p.work_dir.as_deref(), Some("/tmp"));
    assert_eq!(p.init_commands.as_deref(), Some("echo x"));
    let p = LocalTerminalParams::from_extra(&serde_json::json!({}), 80, 24);
    assert!(p.shell.is_none() && p.work_dir.is_none());
    // home/default_shell/expand
    let _ = home_dir();
    assert!(!default_shell().is_empty());
    assert_eq!(expand_home("/abs"), std::path::PathBuf::from("/abs"));
    assert_eq!(expand_home("relative/path"), std::path::PathBuf::from("relative/path"));
    // resolve_work_dir 文件非目录/不存在
    let dir = temp_dir("local-term");
    let file = dir.join("f.txt");
    std::fs::write(&file, "x").unwrap();
    assert!(resolve_work_dir(Some(&file.to_string_lossy())).is_err());
    assert!(resolve_work_dir(Some("/no/such/dir-xyz")).is_err());
    assert_eq!(resolve_work_dir(Some(&dir.to_string_lossy())).unwrap(), dir);
    // validate 空 shell 配置（引号空串）
    let params = LocalTerminalParams { shell: Some("''".into()), ..Default::default() };
    assert!(validate_local_terminal(&params).is_err());
    let params = LocalTerminalParams {
        shell: Some("/bin/sh".into()),
        work_dir: Some(dir.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let (program, wd) = validate_local_terminal(&params).unwrap();
    assert_eq!(program, "/bin/sh");
    assert_eq!(wd, dir);
    // open_dir_in_file_manager 校验（不真开：只测错误路径）
    assert!(open_dir_in_file_manager(&file).is_err());
    assert!(open_dir_in_file_manager(std::path::Path::new("/no/such/dir-xyz")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_terminal_spawn_branches() {
    use lm_remote::local_terminal::*;
    let dir = temp_dir("local-term-spawn");
    // 初始命令多行含空行 + take_reader 二次 None + try_wait/kill 重复
    let params = LocalTerminalParams {
        shell: Some("/bin/sh".into()),
        work_dir: Some(dir.to_string_lossy().into_owned()),
        init_commands: Some("\n\necho lm-multi-init\r\n\n".into()),
        cols: 80,
        rows: 24,
    };
    let session = LocalTerminalSession::spawn(&params).unwrap();
    assert_eq!(session.shell(), "/bin/sh");
    assert_eq!(session.work_dir(), dir.as_path());
    assert!(session.pid().is_some());
    let mut reader = session.take_reader().unwrap();
    assert!(session.take_reader().is_none());
    session.resize(0, 0).unwrap();
    // 读到初始命令输出
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut out = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline && !out.contains("lm-multi-init") {
        if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) {
            out.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    assert!(out.contains("lm-multi-init"), "{out:?}");
    assert!(session.try_wait().is_none());
    session.write(b"exit 7\r").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while session.try_wait().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(session.try_wait(), Some(7));
    session.kill();
    session.kill();
    drop(session);

    // spawn 校验失败
    let params = LocalTerminalParams { shell: Some("/no/such/shell".into()), ..Default::default() };
    assert!(LocalTerminalSession::spawn(&params).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- log_script ----------

#[test]
fn log_script_branches() {
    use lm_remote::log_script::*;
    use std::collections::BTreeMap;
    assert_eq!(log_level("ERROR boom"), "error");
    assert_eq!(log_level("fatal: x"), "error");
    assert_eq!(log_level("panic occurred"), "error");
    assert_eq!(log_level("WARN slow"), "warn");
    assert_eq!(log_level("info ok"), "info");

    assert!(log_tail_command(&[], 10).is_err());
    assert!(log_tail_command(&vec!["/a".into(); 17], 10).is_err());
    assert!(log_tail_command(&[" ".into()], 10).is_err());
    assert!(log_tail_command(&["/a\nb".into()], 10).is_err());
    let cmd = log_tail_command(&["/var/log/a.log".into(), "/var/log/b.log".into()], 0).unwrap();
    assert!(cmd.contains("tail -n 1 -F"));
    let cmd = log_tail_command(&["/var/log/a.log".into()], 99999).unwrap();
    assert!(cmd.contains("tail -n 5000 -F"));
    assert!(log_resume_command("-x", 0, 10).is_err());
    assert!(log_resume_command("/a.log", 0, 10).unwrap().contains("tail -c +1"));

    // parse_log_tail：LM_ 标记行跳过、轮转 gap、默认文件
    let out = "LM_SIZE:1000\nfirst line\nLM_ROTATED\nsecond\nLM_END_SIZE:2000\n==> /var/log/b.log <==\nWARN third\ntail: file truncated\nfourth";
    let lines = parse_log_tail("h1", out, "/var/log/a.log");
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].file, "/var/log/a.log");
    assert!(!lines[1].gap_before.is_empty());
    assert_eq!(lines[2].file, "/var/log/b.log");
    assert_eq!(lines[2].level, "warn");
    assert!(!lines[3].gap_before.is_empty());

    // filter：空关键词、only_errors+关键词、上下文边界
    let all = filter_log_lines(&lines, "", false, 0);
    assert_eq!(all.len(), 4);
    let none = filter_log_lines(&lines, "nomatch", false, 2);
    assert!(none.is_empty());
    let ctx = filter_log_lines(&lines, "third", false, 10);
    assert_eq!(ctx.len(), 4);

    // redact 各形态
    assert_eq!(redact_sensitive("token=abc123 end"), "token=*** end");
    assert_eq!(redact_sensitive("api_key=xyz"), "api_key=***");
    assert!(redact_sensitive("Authorization: Bearer abc.def").contains("Bearer ***"));
    assert!(redact_sensitive("-----BEGIN OPENSSH PRIVATE KEY-----").contains("BEGIN *** PRIVATE KEY"));
    assert_eq!(redact_sensitive("plain text"), "plain text");

    // recorder：record_input 开启、save 文件名清洗、list/cleanup/search 坏行
    let dir = temp_dir("recorder");
    let mut rec = TerminalRecorder::new("my title/with:chars", 0, 0, true);
    assert_eq!((rec.cols, rec.rows), (1, 1));
    rec.record_input("password=hunter2\n");
    rec.record_output("hello world\n");
    assert_eq!(rec.event_count(), 2);
    let cast = rec.to_asciicast();
    assert!(!cast.contains("hunter2"));
    let path = rec.save(&dir).unwrap();
    assert!(path.extension().is_some_and(|e| e == "cast"));
    std::fs::write(dir.join("bad.cast"), "not json\n[bad\n").unwrap();
    std::fs::write(dir.join("note.txt"), "x").unwrap();
    let list = list_recordings(&dir).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].started_at >= list[1].started_at);
    assert_eq!(search_recording(&cast, "hello").len(), 1);
    assert_eq!(search_recording(&cast, "").len(), 2);
    assert!(search_recording("bad\nlines", "x").is_empty());
    assert!(cleanup_recordings(&dir, 0).is_err());
    assert_eq!(cleanup_recordings(&dir.join("nope"), 7).unwrap(), 0);
    assert_eq!(list_recordings(&dir.join("nope")).unwrap().len(), 0);
    // 过期清理：把 mtime 改旧
    let old = dir.join("old.cast");
    std::fs::write(&old, "{}\n").unwrap();
    let past = std::time::SystemTime::now() - Duration::from_secs(30 * 86400);
    let f = std::fs::File::options().write(true).open(&old).unwrap();
    f.set_modified(past).unwrap();
    drop(f);
    assert_eq!(cleanup_recordings(&dir, 7).unwrap(), 1);
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&dir);

    // ScriptLibrary：load 缺失/损坏、upsert 校验、history 上限、remove/categories
    let dir = temp_dir("scripts");
    let path = dir.join("lib.json");
    assert!(ScriptLibrary::load(&path).unwrap().scripts.is_empty());
    std::fs::write(&path, "broken").unwrap();
    assert!(ScriptLibrary::load(&path).is_err());
    let mut lib = ScriptLibrary::default();
    assert!(lib.upsert(ScriptEntry { name: "".into(), content: "x".into(), ..Default::default() }).is_err());
    assert!(lib.upsert(ScriptEntry { name: "n".into(), content: "".into(), ..Default::default() }).is_err());
    for bad_name in ["", "1abc", "a-b", "a b"] {
        let entry = ScriptEntry {
            name: "n".into(),
            content: "echo {{x}}".into(),
            params: vec![ScriptParam { name: bad_name.into(), ..Default::default() }],
            ..Default::default()
        };
        assert!(lib.upsert(entry).is_err(), "{bad_name}");
    }
    let mut entry = lib
        .upsert(ScriptEntry {
            name: "deploy".into(),
            category: "ops".into(),
            content: "echo {{target}} {{secret}} {{unknown}}".into(),
            params: vec![
                ScriptParam { name: "target".into(), default: "web1".into(), ..Default::default() },
                ScriptParam { name: "secret".into(), secret: true, required: true, label: "密钥".into(), ..Default::default() },
            ],
            ..Default::default()
        })
        .unwrap();
    // 内容不变 upsert 不涨版本
    let same = lib.upsert(entry.clone()).unwrap();
    assert_eq!(same.version, 1);
    // 反复改内容冲 history 上限 20
    for i in 0..25 {
        entry.content = format!("echo v{i} {{{{target}}}} {{{{secret}}}} {{{{unknown}}}}");
        entry = lib.upsert(entry).unwrap();
    }
    assert_eq!(entry.history.len(), 20);
    assert!(entry.version >= 25);
    lib.upsert(ScriptEntry {
        name: "other".into(),
        category: "db".into(),
        content: "echo hi".into(),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(lib.categories(), vec!["db", "ops"]);
    lib.save(&path).unwrap();
    let loaded = ScriptLibrary::load(&path).unwrap();
    assert_eq!(loaded.scripts.len(), 2);
    assert!(lib.remove(&entry.id));
    assert!(!lib.remove(&entry.id));

    // render：默认值、必填缺失（label）、未声明占位警告、无闭合占位
    let mut values = BTreeMap::new();
    values.insert("secret".to_string(), "s3cr3t".to_string());
    let (rendered, warnings) = render_script(&entry, &values).unwrap();
    assert!(rendered.contains("'web1'"));
    assert!(rendered.contains("'s3cr3t'"));
    assert_eq!(warnings.len(), 1);
    let err = render_script(&entry, &BTreeMap::new()).unwrap_err();
    assert!(err.to_string().contains("密钥"), "{err}");
    let unclosed = ScriptEntry { content: "echo {{oops".into(), ..Default::default() };
    let (_, warnings) = render_script(&unclosed, &BTreeMap::new()).unwrap();
    assert!(warnings.is_empty());

    // preview：空目标报错、敏感脱敏
    assert!(script_preview(&entry, &values, &[]).is_err());
    let preview = script_preview(&entry, &values, &["web1".into()]).unwrap();
    assert!(!preview["rendered_preview"].as_str().unwrap().contains("s3cr3t"));

    // batch
    assert!(batch_plan(&[], 2).is_empty());
    assert_eq!(batch_plan(&["a".into()], 0).len(), 1);
    let ok = vec![BatchRunResult { host: "a".into(), exit_code: Some(0), status: "ok".into(), ..Default::default() }];
    assert!(!should_stop_batch(&ok, true));
    assert!(!should_stop_batch(&[], true));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- server_admin ----------

#[test]
fn server_admin_branches() {
    use lm_remote::server_admin::*;
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    assert!(check_unit_name("nginx.service", "服务").is_ok());
    assert!(check_unit_name("user@1000.service", "服务").is_ok());
    assert!(check_unit_name("", "服务").is_err());
    assert!(check_unit_name("-bad", "服务").is_err());
    assert!(check_unit_name("a b", "服务").is_err());
    assert!(check_unit_name(&"x".repeat(129), "服务").is_err());

    // overview 缺段 notes + NAME 兜底 + ifconfig 行
    let o = parse_overview("");
    assert_eq!(o.notes.len(), 3);
    let o = parse_overview(
        "LM_OS\nNAME=\"Alpine\"\nLinux 6.6.0 aarch64\nLM_HOST\nonlyhost\nLM_NET\ninet 10.0.0.5 netmask 255.0.0.0\nLM_SVC\nrunning\n",
    );
    assert_eq!(o.os_name, "Alpine");
    assert_eq!(o.kernel, "Linux 6.6.0");
    assert_eq!(o.hostname, "onlyhost");
    assert_eq!(o.addresses.len(), 1);
    assert_eq!(o.system_state, "running");

    // ssh config：= 分隔、Match 段、多别名、Port 无效/0、多 IdentityFile
    let text = "Host=web extra\n  HostName=1.2.3.4\n  Port abc\n  IdentityFile ~/.ssh/a\n  IdentityFile ~/.ssh/b\nMatch user bob\n  HostName 9.9.9.9\nHost db\n  Port 0\n";
    let hosts = parse_ssh_config(text, &[]);
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts[0].alias, "web");
    assert_eq!(hosts[0].hostname, "1.2.3.4");
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("多个别名")));
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("Port 值无效")));
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("多个 IdentityFile")));
    assert_eq!(hosts[1].port, 22);
    assert!(parse_ssh_config("", &[]).is_empty());
    assert!(parse_ssh_config("# only comment\n\n", &[]).is_empty());

    // systemd 空输出/命令 clamp
    assert!(parse_systemd_units("").is_empty());
    assert!(systemd_logs_command("nginx.service", 0).unwrap().contains("-n 1"));
    assert!(systemd_logs_command("nginx.service", 99999).unwrap().contains("-n 5000"));
    for action in ["start", "stop", "restart", "reload", "enable", "disable"] {
        assert!(systemd_action_command("a.service", action).is_ok());
    }

    // cron 字段形态与错误
    let s = parse_cron_schedule("*/15 9-17/2 1,15 jan-mar mon-fri").unwrap();
    assert_eq!(s.minutes, vec![0, 15, 30, 45]);
    assert_eq!(s.months, vec![1, 2, 3]);
    assert_eq!(s.dow, vec![1, 2, 3, 4, 5]);
    let s = parse_cron_schedule("0 0 * * 7").unwrap();
    assert_eq!(s.dow, vec![0]);
    for bad in [
        "@reboot", "*/0 * * * *", "5-2 * * * *", "60 * * * *", "* 24 * * *",
        "* * 0 * *", "* * * 13 *", "* * * * 8", "a b c d e", "1,,2 * * * *",
        "* * * * * extra", "",
    ] {
        assert!(parse_cron_schedule(bad).is_err(), "{bad}");
    }
    for alias in ["@yearly", "@annually", "@monthly", "@weekly", "@daily", "@midnight", "@hourly"] {
        assert!(parse_cron_schedule(alias).is_ok(), "{alias}");
    }
    // next runs：闰日、count 0
    let from = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    let runs = cron_next_runs("0 0 29 2 *", from, 1).unwrap();
    assert_eq!(runs[0].to_string(), "2028-02-29 00:00:00");
    assert!(cron_next_runs("* * * * *", from, 0).unwrap().is_empty());
    assert!(cron_next_runs("bad", from, 1).is_err());

    // crontab：环境变量/注释/@daily/缺命令
    let entries = parse_crontab("# c1\nMAILTO=a@b.c\n@daily /opt/daily.sh\n@weekly\n0 3 * * *\n");
    assert_eq!(entries.len(), 4);
    assert!(entries[0].is_env && entries[0].comment == "c1");
    assert!(entries[1].valid);
    assert!(!entries[2].valid);
    assert!(!entries[3].valid);

    // line_diff / cron_write 定界符冲突
    let (removed, added) = line_diff("a\nb\n", "a\nb\n");
    assert!(removed.is_empty() && added.is_empty());
    assert!(cron_write_command("", "0 3 * * * echo LM_CRON_EOF").is_err());
    assert!(cron_write_command("LM_CRON_EOF", "0 3 * * * /a.sh").is_err());

    // tmux
    assert!(parse_tmux_sessions("LM_NO_TMUX").is_err());
    assert!(parse_tmux_sessions("no server running on /tmp/tmux").unwrap().is_empty());
    assert!(parse_tmux_sessions("no sessions").unwrap().is_empty());
    let sessions = parse_tmux_sessions("main\t3\t1\tMon Dec 22\nwork\t1\t0\tTue Dec 23\nbadline").unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].attached && sessions[0].windows == 3);
    assert!(!sessions[1].attached);
    assert!(tmux_command("create", "s1", "").unwrap().contains("new-session -d -s 's1'"));
    assert!(tmux_command("create", "s1", "htop").unwrap().contains("'htop'"));
    assert!(tmux_command("attach", "s1", "").unwrap().contains("attach-session"));
    assert!(tmux_command("detach", "s1", "").unwrap().contains("detach-client"));
    assert!(tmux_command("kill", "s1", "").unwrap().contains("kill-session"));
    assert!(tmux_command("rename", "s1", "s2").unwrap().contains("rename-session"));
    assert!(tmux_command("rename", "s1", "bad name").is_err());
    assert!(tmux_command("bogus", "s1", "").is_err());
    assert!(tmux_command("kill", "bad;name", "").is_err());

    // software/host 校验/connectivity
    assert!(parse_software("").is_empty());
    assert_eq!(parse_software("onlyname\n").len(), 0);
    assert!(dns_command("example.com").is_ok());
    assert!(dns_command("").is_err());
    assert!(dns_command("-bad.com").is_err());
    assert!(dns_command("bad host").is_err());
    assert!(connectivity_command("::1", 80, 0).unwrap().contains("timeout 1"));
    assert!(connectivity_command("h", 80, 999).unwrap().contains("timeout 30"));
    let r = parse_connectivity("LM_CONN_FAIL host=x port=80 timeout=5s", "x:80");
    assert!(!r.ok && r.detail.contains("失败"));
    let r = parse_connectivity("some error output", "x:80");
    assert!(!r.ok && r.detail.contains("some error"));
    let r = parse_connectivity("LM_CONN_OK", "x:80");
    assert!(r.ok && r.latency_ms.is_none());
}

#[test]
fn platform_service_branches() {
    use lm_remote::server_admin::*;
    for (platform, label) in [
        (RemotePlatform::LinuxSystemd, "Linux (systemd)"),
        (RemotePlatform::LinuxOpenRc, "Linux (OpenRC)"),
        (RemotePlatform::LinuxSysV, "Linux (SysVinit)"),
        (RemotePlatform::MacOs, "macOS (launchd)"),
        (RemotePlatform::Windows, "Windows (服务)"),
        (RemotePlatform::Unknown, "未知平台"),
    ] {
        assert_eq!(platform.label(), label);
        assert!(!service_list_command(platform).is_empty());
    }
    assert_eq!(parse_platform("Windows_NT"), RemotePlatform::Windows);
    assert_eq!(parse_platform("rc-service=yes"), RemotePlatform::LinuxOpenRc);
    assert_eq!(parse_platform("Linux"), RemotePlatform::LinuxSysV);
    assert_eq!(parse_platform("plan9"), RemotePlatform::Unknown);

    // OpenRC
    let units = parse_service_list(
        RemotePlatform::LinuxOpenRc,
        "Runlevel: default\n sshd [ started ]\n cron [ stopped ]\nntpd\nbad line here!\n",
    );
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[1].active, "inactive");
    // SysV
    let units = parse_service_list(
        RemotePlatform::LinuxSysV,
        " [ + ]  sshd\n [ - ]  cron\n [ ? ]  x11\nnot a service line",
    );
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[2].active, "unknown");
    // macOS
    let units = parse_service_list(
        RemotePlatform::MacOs,
        "PID\tStatus\tLabel\n123\t0\tcom.example.agent\n-\t0\tcom.example.stopped",
    );
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[1].active, "inactive");
    // Windows
    let units = parse_service_list(
        RemotePlatform::Windows,
        "Spooler|Running|Print Spooler\nW32Time|Stopped|Windows Time\n|Running|bad",
    );
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].description, "Print Spooler");
    assert_eq!(units[1].active, "inactive");

    // service_action_command 五平台全操作
    for platform in [
        RemotePlatform::LinuxSystemd,
        RemotePlatform::LinuxOpenRc,
        RemotePlatform::LinuxSysV,
        RemotePlatform::MacOs,
        RemotePlatform::Windows,
        RemotePlatform::Unknown,
    ] {
        for op in ["start", "stop", "restart", "enable", "disable"] {
            assert!(service_action_command(platform, "nginx", op).is_ok(), "{platform:?} {op}");
        }
        assert!(service_action_command(platform, "nginx", "bogus").is_err());
        assert!(service_action_command(platform, "bad;name", "start").is_err());
    }
    // status：非 systemd 平台有命令；systemd 走 systemd_action_command 不支持 status
    for platform in [
        RemotePlatform::LinuxOpenRc,
        RemotePlatform::LinuxSysV,
        RemotePlatform::MacOs,
        RemotePlatform::Windows,
    ] {
        assert!(service_action_command(platform, "nginx", "status").is_ok(), "{platform:?}");
    }
    assert!(service_action_command(RemotePlatform::LinuxOpenRc, "nginx", "enable")
        .unwrap()
        .contains("rc-update add"));
    assert!(service_action_command(RemotePlatform::Windows, "nginx", "start")
        .unwrap()
        .contains("Start-Service"));
}
