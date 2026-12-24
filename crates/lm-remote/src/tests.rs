use super::telnet_proto::*;
use super::*;

#[test]
fn iac_filter_strips_negotiation_and_replies() {
    // IAC WILL ECHO, "hi", IAC DO WINDOW_SIZE, IAC IAC, "!"
    let input = [IAC, WILL, OPT_ECHO, b'h', b'i', IAC, DO, OPT_WINDOW_SIZE, IAC, IAC, b'!'];
    let (data, replies) = filter_iac(&input);
    assert_eq!(data, vec![b'h', b'i', 255, b'!']);
    assert_eq!(
        replies,
        vec![IAC, DO, OPT_ECHO, IAC, WILL, OPT_WINDOW_SIZE,
            IAC, SB, OPT_WINDOW_SIZE, 0, 80, 0, 24, IAC, SE]
    );
}

#[test]
fn iac_filter_rejects_unknown_and_subnegotiation() {
    // IAC WILL 99（未知选项应 DONT）, IAC SB 24 ... IAC SE, "ok"
    let input = [
        IAC, WILL, 99, IAC, SB, OPT_TERMINAL_TYPE, 0, b'x', IAC, SE, b'o', b'k',
    ];
    let (data, replies) = filter_iac(&input);
    assert_eq!(data, b"ok");
    assert_eq!(replies, vec![IAC, DONT, 99]);
}

#[test]
fn iac_filter_cross_packet() {
    let mut f = IacFilter::default();
    let (d1, r1) = f.feed(&[b'a', IAC, WILL]);
    assert_eq!(d1, b"a");
    assert!(r1.is_empty());
    let (d2, r2) = f.feed(&[OPT_ECHO, b'b']);
    assert_eq!(d2, b"b");
    assert_eq!(r2, vec![IAC, DO, OPT_ECHO]);
}

#[test]
fn escape_roundtrip() {
    let raw = [1u8, 255, 2, 255, 255];
    let escaped = escape_iac(&raw);
    let (data, _) = filter_iac(&escaped);
    assert_eq!(data, raw);
}

#[tokio::test]
async fn telnet_connect_refused_is_err() {
    let params = TelnetParams {
        host: "127.0.0.1".into(),
        port: 1,
        connect_timeout_secs: 3,
        ..Default::default()
    };
    assert!(TelnetConnection::connect(&params).await.is_err());
}

#[tokio::test]
async fn telnet_loopback_echo_with_negotiation() {
    // 本地起一个假 telnet 服务：先发协商，再回显收到的数据。
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        sock.write_all(&[IAC, WILL, OPT_ECHO]).await.unwrap();
        let mut buf = [0u8; 64];
        // 读协商应答 + 数据，整体回显
        let n = sock.read(&mut buf).await.unwrap();
        sock.write_all(&buf[..n]).await.unwrap();
    });
    let params = TelnetParams {
        host: "127.0.0.1".into(),
        port: addr.port(),
        connect_timeout_secs: 3,
        ..Default::default()
    };
    let mut conn = TelnetConnection::connect(&params).await.unwrap();
    conn.send(b"ping").await.unwrap();
    // 服务端回显里含协商应答字节，客户端过滤后应只剩 ping（可能分包，累积读）
    let mut got = Vec::new();
    for _ in 0..4 {
        match tokio::time::timeout(Duration::from_secs(2), conn.recv()).await {
            Ok(Ok(Some(chunk))) => {
                got.extend(chunk);
                if got.len() >= 4 {
                    break;
                }
            }
            _ => break,
        }
    }
    assert_eq!(got, b"ping");
}

#[test]
fn serial_params_validate_and_list() {
    let mut p = SerialParams {
        port_name: "/dev/ttyUSB0".into(),
        baud_rate: 115200,
        data_bits: 8,
        stop_bits: 1,
        parity: Parity::None,
        timeout_ms: 100,
        stop_bits_x2: 2,
        flow_control: FlowControl::None,
        dtr: None,
        rts: None,
    };
    assert!(p.validate().is_ok());
    p.data_bits = 9;
    assert!(p.validate().is_err());
    // 枚举真实执行（结果可为空）
    let _ = list_serial_ports().unwrap();
    // 打开不存在的串口真实 Err
    let bad = SerialParams {
        port_name: "/dev/lm-nonexistent-serial".into(),
        ..p.clone()
    };
    let bad = SerialParams { data_bits: 8, ..bad };
    assert!(SerialConnection::open(&bad).is_err());
}

#[test]
fn charset_gbk_chinese_roundtrip() {
    use super::charset::Charset;
    let text = "中文测试·串口·终端 abc 123";
    for cs in [Charset::Gbk, Charset::Gb2312, Charset::Gb18030, Charset::Utf8] {
        let bytes = cs.encode(text);
        assert_eq!(cs.decode(&bytes), text, "{cs:?}");
    }
    // GBK 字节确实不是 UTF-8（真转码而非透传）
    assert_ne!(Charset::Gbk.encode("中文"), "中文".as_bytes());
    assert_eq!(Charset::Gbk.encode("中文"), vec![0xD6, 0xD0, 0xCE, 0xC4]);
}

#[test]
fn charset_streaming_split_boundary_no_garbage() {
    use super::charset::Charset;
    // GBK 中文逐字节喂入：分包边界不能出替换字符
    let bytes = Charset::Gbk.encode("中文分包边界测试");
    let mut dec = Charset::Gbk.decoder();
    let mut out = String::new();
    for b in &bytes {
        out.push_str(&dec.decode_chunk(&[*b]));
    }
    out.push_str(&dec.finish());
    assert_eq!(out, "中文分包边界测试");
    assert!(!out.contains('\u{FFFD}'));
    // UTF-8 三字节字在中间断开同样不乱码
    let bytes = "终端".as_bytes();
    let mut dec = Charset::Utf8.decoder();
    let mut out = dec.decode_chunk(&bytes[..2]);
    out.push_str(&dec.decode_chunk(&bytes[2..]));
    out.push_str(&dec.finish());
    assert_eq!(out, "终端");
    // 残缺序列 finish 时才产出替换字符
    let mut dec = Charset::Gbk.decoder();
    assert_eq!(dec.decode_chunk(&[0xD6]), "");
    assert!(dec.finish().contains('\u{FFFD}'));
}

#[test]
fn charset_latin1_ascii_and_parse() {
    use super::charset::Charset;
    // 真 ISO-8859-1：0x80 是控制符 U+0080，不是 windows-1252 的 €
    assert_eq!(Charset::Iso8859_1.decode(&[0x80, 0xE9]), "\u{80}\u{E9}");
    assert_eq!(Charset::Iso8859_1.encode("caf\u{E9}中"), vec![b'c', b'a', b'f', 0xE9, b'?']);
    assert_eq!(Charset::Ascii.decode(&[b'a', 0x80]), "a\u{FFFD}");
    assert_eq!(Charset::Ascii.encode("a中b"), b"a?b");
    assert_eq!(Charset::parse("latin1"), Some(Charset::Iso8859_1));
    assert_eq!(Charset::parse("GB18030"), Some(Charset::Gb18030));
    assert_eq!(Charset::parse(""), Some(Charset::Utf8));
    assert_eq!(Charset::parse("koi8-r"), None);
    // GBK 无法表示的字符编码为 ?，不出现数值字符引用
    let enc = Charset::Gbk.encode("a\u{1F600}b");
    assert_eq!(enc, b"a?b");
}

#[test]
fn serial_params_from_extra_and_driver_mapping() {
    // 配置编辑器表单形态（extra.config 字符串）
    let extra = serde_json::json!({"config": {
        "baudRate": "9600", "dataBits": "7", "stopBits": "2", "parity": "偶校验(Even)"}});
    let p = SerialParams::from_extra("/dev/ttyUSB0", &extra).unwrap();
    assert_eq!(p.summary(), "9600 7E2");
    let (db, sb, par) = p.driver_settings();
    assert_eq!(format!("{db:?}"), "Seven");
    assert_eq!(format!("{sb:?}"), "Two");
    assert_eq!(format!("{par:?}"), "Even");
    // 顶层键数字形态
    let extra = serde_json::json!({"baud_rate": 57600, "data_bits": 8, "stop_bits": 1, "parity": "odd"});
    let p = SerialParams::from_extra("COM3", &extra).unwrap();
    assert_eq!(p.summary(), "57600 8O1");
    // 缺省 115200 8N1
    let p = SerialParams::from_extra("COM3", &serde_json::json!({})).unwrap();
    assert_eq!(p.summary(), "115200 8N1");
    // Mark/Space 与 1.5 停止位真解析（平台不支持时打开前明确报错）
    // 1.5 停止位仅 Windows DCB 支持：非 Windows 明确报错不静默降级
    let r = SerialParams::from_extra("COM3",
        &serde_json::json!({"config": {"stopBits": "1.5", "parity": "标记(Mark)",
            "flowControl": "硬件 RTS/CTS"}}));
    #[cfg(windows)]
    {
        let p = r.unwrap();
        assert_eq!(p.stop_bits_x2, 3);
        assert_eq!(p.parity, Parity::Mark);
        assert_eq!(p.flow_control, FlowControl::Hardware);
    }
    #[cfg(not(windows))]
    assert!(r.is_err());
    let p = SerialParams::from_extra("COM3",
        &serde_json::json!({"config": {"parity": "标记(Mark)",
            "flowControl": "软件 XON/XOFF"}}));
    #[cfg(any(target_os = "linux", windows))]
    {
        let p = p.unwrap();
        assert_eq!(p.parity, Parity::Mark);
        assert_eq!(p.flow_control, FlowControl::Software);
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    assert!(p.is_err());
    let bad = serde_json::json!({"config": {"dataBits": "9"}});
    assert!(SerialParams::from_extra("COM3", &bad).is_err());
}

#[test]
fn platform_probe_and_service_parse() {
    assert_eq!(server_admin::parse_platform("Linux x\nsystemctl=yes"), server_admin::RemotePlatform::LinuxSystemd);
    assert_eq!(server_admin::parse_platform("Darwin\nlaunchctl=yes"), server_admin::RemotePlatform::MacOs);
    assert_eq!(server_admin::parse_platform("Microsoft Windows [Version 10]"), server_admin::RemotePlatform::Windows);
    let units = server_admin::parse_service_list(server_admin::RemotePlatform::LinuxSystemd,
        "nginx.service loaded active running A web server\n");
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].name, "nginx.service");
}

#[test]
fn auto_login_state_machine_and_log_redaction() {
    let mut login = sessions::AutoLogin::new(vec![
        sessions::AutoLoginStep { expect: "login:".into(), send: "admin".into(), secret: false },
        sessions::AutoLoginStep { expect: "password:".into(), send: "s3cret".into(), secret: true },
    ]);
    assert_eq!(login.feed(b"switch login: ").map(|v| v.0), Some("admin".to_string()));
    assert_eq!(login.feed(b"Password: ").map(|v| v.0), Some("s3cret".to_string()));
    assert!(login.done);
    let dir = std::env::temp_dir().join(format!("lm-session-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.log");
    let mut log = sessions::SessionLog::open(path.clone(), 1024, vec!["s3cret".into()]);
    log.record("out", b"pw=s3cret ok");
    drop(log);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("s3cret"), "{text}");
    assert!(text.contains("******"));
    let _ = std::fs::remove_dir_all(&dir);
}
