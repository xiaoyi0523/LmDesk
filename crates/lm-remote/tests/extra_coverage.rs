//! lm-remote 补测：PTY 冒充串口、Telnet 长会话、编码/参数/脚本纯函数分支。

use lm_remote::charset::{Charset, CHARSET_NAMES};
use lm_remote::sessions::{parse_hex, to_hex, AutoLogin, AutoLoginStep, SerialSession, SessionLog, TelnetSession};
use lm_remote::telnet_proto::*;
use lm_remote::*;
use std::io::{Read, Write};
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

// ---------- PTY 冒充串口（Unix PTY；Windows 无 posix_openpt，跳过） ----------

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

#[cfg(target_os = "linux")]
#[test]
fn serial_over_pty() {
    let mut pty = open_pty();
    // PTY 没有调制解调信号线，open 时带 dtr/rts 会 ENOTTY；
    // 信号线在下方 set_dtr/set_rts 处单独验证（忽略结果）
    let params = serial_params(&pty.slave_path);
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


// —— 以下为按主题拆分出的子模块 ——
#[path = "extra_coverage/telnet_sessions.rs"]
mod telnet_sessions;
#[allow(unused_imports)] use telnet_sessions::*;
#[path = "extra_coverage/charset_local.rs"]
mod charset_local;
#[allow(unused_imports)] use charset_local::*;
#[path = "extra_coverage/log_admin.rs"]
mod log_admin;
#[allow(unused_imports)] use log_admin::*;
