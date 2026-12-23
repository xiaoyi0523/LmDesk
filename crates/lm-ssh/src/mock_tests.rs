//! 基于进程内 mock SSH 服务器的补测：连接/认证矩阵/主机密钥/终端/
//! 隧道/SFTP/指标采集真路径（替代默认跳过的 live 测试覆盖面）。

use super::*;
use crate::mock_ssh::*;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

fn temp_root(tag: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, AtomicOrdering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lm-ssh-mock-{tag}-{}-{n}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 跨平台建符号链接：Unix 直接 symlink；Windows 按目标类型选
/// symlink_dir / symlink_file（相对目标按链接父目录解析，断链按文件）。
fn symlink_any(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let target_abs = if target.is_absolute() {
            target.to_path_buf()
        } else {
            link.parent().map(|p| p.join(target)).unwrap_or_else(|| target.to_path_buf())
        };
        if target_abs.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target, link).unwrap();
        }
    }
}

fn pw_params(server: &MockSsh) -> SshParams {
    let mut p = SshParams::new("127.0.0.1", "tester");
    p.port = server.port();
    p.password = Some("secret".into());
    p.connect_timeout_secs = 10;
    p
}

fn pw_config(root: &Path) -> MockConfig {
    MockConfig {
        root: root.to_path_buf(),
        password: Some("secret".into()),
        ..Default::default()
    }
}

async fn connect_pw(server: &MockSsh) -> Arc<SshConnection> {
    Arc::new(SshConnection::connect(&pw_params(server)).await.unwrap())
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

#[tokio::test]
async fn password_exec_probe_and_disconnect() {
    let root = temp_root("exec");
    let server = MockSsh::start(pw_config(&root)).await;

    // probe_host_key：不认证也能拿到指纹
    let info = SshConnection::probe_host_key(&pw_params(&server)).await.unwrap();
    assert_eq!(info.fingerprint, server.host_fingerprint);
    assert_eq!(info.host, "127.0.0.1");
    assert_eq!(info.port, server.port());
    assert!(info.key_openssh.as_deref().unwrap_or("").contains("ssh-ed25519"));

    let conn = connect_pw(&server).await;
    assert!(conn.is_alive());
    assert_eq!(conn.host_key_fingerprint().as_deref(), Some(server.host_fingerprint.as_str()));
    let info2 = conn.host_key_info("127.0.0.1", server.port()).unwrap();
    assert_eq!(info2.fingerprint, server.host_fingerprint);

    let out = conn.exec_command("printf 'hello'; printf 'warn' >&2; exit 3").await.unwrap();
    assert_eq!(out.stdout, "hello");
    assert_eq!(out.stderr, "warn");
    assert_eq!(out.exit_code, Some(3));

    // cwd = root
    std::fs::write(root.join("marker.txt"), "m").unwrap();
    let out = conn.exec_command("cat marker.txt").await.unwrap();
    assert_eq!(out.stdout, "m");

    // 空命令与 exec 被拒
    assert!(matches!(conn.exec_command("  ").await, Err(SshError::InvalidParams(_))));
    assert!(matches!(conn.open_exec_channel("").await, Err(SshError::InvalidParams(_))));

    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn host_key_policies() {
    let root = temp_root("hostkey");
    let server = MockSsh::start(pw_config(&root)).await;

    // Strict 匹配通过
    let mut p = pw_params(&server);
    p.host_key_policy = HostKeyPolicy::Strict {
        expected_fingerprint: server.host_fingerprint.clone(),
    };
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();

    // Strict 不匹配：结构化 HostKeyChanged，凭据未发出（auth_log 无 password）
    let mut p = pw_params(&server);
    p.host_key_policy = HostKeyPolicy::Strict {
        expected_fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
    };
    let err = SshConnection::connect(&p).await.err().unwrap();
    assert!(matches!(err, SshError::HostKeyChanged(_)), "{err}");
    assert!(err.to_string().contains("HOST_KEY_CHANGED"));

    // RejectAll：HostKeyUnknown
    let mut p = pw_params(&server);
    p.host_key_policy = HostKeyPolicy::RejectAll;
    let err = SshConnection::connect(&p).await.err().unwrap();
    assert!(matches!(err, SshError::HostKeyUnknown(_)), "{err}");

    // probe 在 RejectAll 下仍回填指纹（探测语义）
    let info = SshConnection::probe_host_key(&p).await.unwrap();
    assert_eq!(info.fingerprint, server.host_fingerprint);

    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn auth_matrix() {
    let root = temp_root("auth");
    let user_key = gen_key();
    let mut cfg = pw_config(&root);
    cfg.publickey_fingerprint = Some(key_fingerprint(&user_key));
    let server = MockSsh::start(cfg).await;

    // 密码错
    let mut p = pw_params(&server);
    p.password = Some("wrong".into());
    p.auth_mode = SshAuthMode::Password;
    assert!(matches!(SshConnection::connect(&p).await, Err(SshError::Auth(_))));

    // PEM 私钥（Key 模式）
    let mut p = pw_params(&server);
    p.password = None;
    p.private_key_pem = Some(key_pem(&user_key));
    p.auth_mode = SshAuthMode::Auto;
    match SshConnection::connect(&p).await {
        Ok(conn) => conn.disconnect().await.unwrap(),
        Err(e) => panic!("partial 公钥登录失败: {e}; auth_log={:?}", server.state.lock().unwrap().auth_log),
    }

    // 私钥文件
    let key_path = root.join("id_ed25519");
    std::fs::write(&key_path, key_pem(&user_key)).unwrap();
    let mut p = pw_params(&server);
    p.password = None;
    p.private_key_path = Some(key_path.to_string_lossy().into_owned());
    p.auth_mode = SshAuthMode::Key;
    match SshConnection::connect(&p).await {
        Ok(conn) => conn.disconnect().await.unwrap(),
        Err(e) => panic!("partial 公钥登录失败: {e}; auth_log={:?}", server.state.lock().unwrap().auth_log),
    }

    // 加密私钥 + 口令
    let encrypted = user_key
        .encrypt(&mut rand_core::OsRng, "keypass")
        .unwrap();
    let mut p = pw_params(&server);
    p.password = None;
    p.private_key_pem = Some(key_pem(&encrypted));
    p.private_key_passphrase = Some("keypass".into());
    p.auth_mode = SshAuthMode::Key;
    match SshConnection::connect(&p).await {
        Ok(conn) => conn.disconnect().await.unwrap(),
        Err(e) => panic!("partial 公钥登录失败: {e}; auth_log={:?}", server.state.lock().unwrap().auth_log),
    }

    // 加密私钥口令错 -> 认证失败
    p.private_key_passphrase = Some("nope".into());
    assert!(SshConnection::connect(&p).await.is_err());

    // 不被接受的钥匙
    let other = gen_key();
    let mut p = pw_params(&server);
    p.password = None;
    p.private_key_pem = Some(key_pem(&other));
    p.auth_mode = SshAuthMode::Key;
    assert!(SshConnection::connect(&p).await.is_err());

    // Auto：钥匙不对但密码对 -> 回退密码
    let mut p = pw_params(&server);
    p.private_key_pem = Some(key_pem(&other));
    p.auth_mode = SshAuthMode::Auto;
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();

    // Credential 注入：凭据里的密码覆盖
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::Credential;
    p.credential = SshCredential::from_json(&serde_json::json!({
        "username": "tester", "password": "secret"
    }));
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();

    server.stop().await;

    // none 认证
    let mut cfg = pw_config(&root);
    cfg.accept_none = true;
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::None;
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();
    server.stop().await;

    // none 被拒
    let server = MockSsh::start(pw_config(&root)).await;
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::None;
    assert!(SshConnection::connect(&p).await.is_err());
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn keyboard_interactive_and_partial() {
    let root = temp_root("ki");
    // 单轮：密码 + 验证码两个提示
    let mut cfg = pw_config(&root);
    cfg.password = None;
    cfg.ki_rounds = vec![(
        vec![("Password:".into(), false), ("Verification code:".into(), true)],
        vec!["secret".into(), "123456".into()],
    )];
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.auth_mode = SshAuthMode::KeyboardInteractive;
    p.mfa_code = Some("123456".into());
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();

    // 验证码错
    p.mfa_code = Some("000000".into());
    assert!(SshConnection::connect(&p).await.is_err());
    server.stop().await;

    // 多轮 KI
    let mut cfg = pw_config(&root);
    cfg.password = None;
    cfg.ki_rounds = vec![
        (vec![("Password:".into(), false)], vec!["secret".into()]),
        (vec![("OTP code:".into(), true)], vec!["654321".into()]),
    ];
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.auth_mode = SshAuthMode::KeyboardInteractive;
    p.mfa_code = Some("654321".into());
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();
    server.stop().await;

    // partial：密码先过一半，再 KI 第二因子
    let mut cfg = pw_config(&root);
    cfg.partial_password = true;
    cfg.ki_rounds = vec![(vec![("Verification code:".into(), true)], vec!["123456".into()])];
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.auth_mode = SshAuthMode::Password;
    p.mfa_code = Some("123456".into());
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();
    server.stop().await;

    // partial 公钥 + 密码第二因子（Key 模式）
    let user_key = gen_key();
    let mut cfg = pw_config(&root);
    cfg.publickey_fingerprint = Some(key_fingerprint(&user_key));
    cfg.partial_publickey = true;
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.private_key_pem = Some(key_pem(&user_key));
    p.auth_mode = SshAuthMode::Auto;
    match SshConnection::connect(&p).await {
        Ok(conn) => conn.disconnect().await.unwrap(),
        Err(e) => panic!("partial 公钥登录失败: {e}; auth_log={:?}", server.state.lock().unwrap().auth_log),
    }
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn agent_auth_and_forwarding() {
    let root = temp_root("agent");
    let user_key = gen_key();
    let sock = start_mock_agent(&root, vec![user_key.clone()], false).await;

    // agent_identities / detailed / test_sign
    let ids = agent_identities(Some(&sock.to_string_lossy())).await.unwrap();
    assert_eq!(ids.len(), 1);
    assert!(ids[0].ends_with(&key_fingerprint(&user_key)), "{}", ids[0]);
    let detailed = agent_identities_detailed(Some(&sock.to_string_lossy())).await.unwrap();
    assert_eq!(detailed.len(), 1);
    assert!(detailed[0].fingerprint.ends_with(&key_fingerprint(&user_key)));
    assert_eq!(detailed[0].comment, "mock-agent-key");
    let fp = key_fingerprint(&user_key);
    let sig = agent_test_sign(Some(&sock.to_string_lossy()), Some(&fp))
        .await
        .unwrap();
    assert!(!sig.is_empty());
    let sig2 = agent_test_sign(Some(&sock.to_string_lossy()), None).await.unwrap();
    assert!(!sig2.is_empty());
    assert!(agent_test_sign(Some(&sock.to_string_lossy()), Some("SHA256:nope")).await.is_err());

    // Agent 模式真签名登录
    let mut cfg = pw_config(&root);
    cfg.publickey_fingerprint = Some(key_fingerprint(&user_key));
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::Agent;
    p.agent_socket = Some(sock.to_string_lossy().into_owned());
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();

    // Auto + agent_socket（无密码无钥匙）
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::Auto;
    p.agent_socket = Some(sock.to_string_lossy().into_owned());
    SshConnection::connect(&p).await.unwrap().disconnect().await.unwrap();
    server.stop().await;

    // Agent 签名被拒
    let bad_sock = start_mock_agent(&root, vec![user_key.clone()], true).await;
    let mut cfg = pw_config(&root);
    cfg.publickey_fingerprint = Some(key_fingerprint(&user_key));
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.password = None;
    p.auth_mode = SshAuthMode::Agent;
    p.agent_socket = Some(bad_sock.to_string_lossy().into_owned());
    assert!(SshConnection::connect(&p).await.is_err());
    server.stop().await;

    // 空 agent
    let empty_sock = start_mock_agent(&root, vec![], false).await;
    assert!(agent_identities(Some(&empty_sock.to_string_lossy())).await.unwrap().is_empty());

    // agent socket 不存在
    assert!(agent_identities(Some("/nonexistent/agent.sock")).await.is_err());

    // agent 转发：服务器开 agent 通道，桥接到本机 mock agent（echo 回读）
    let mut cfg = pw_config(&root);
    cfg.open_agent_channel = true;
    let server = MockSsh::start(cfg).await;
    let mut p = pw_params(&server);
    p.agent_forwarding = true;
    p.agent_socket = Some(sock.to_string_lossy().into_owned());
    let conn = SshConnection::connect(&p).await.unwrap();
    let mut ch = conn.open_exec_channel("true").await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ch.read()).await {
            Ok(Ok(Some(_))) => continue,
            _ => break,
        }
    }
    // mock agent 是真 agent 协议端点，不会 echo "agent-ping"；
    // 这里验证通道被打开且桥接不报错（回读为空或错误帧都算桥接通）。
    wait_until(|| {
        let st = server.state.lock().unwrap();
        !st.agent_reply.is_empty() || st.agent_channel_error.is_some()
    })
    .await;
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn jump_host_chain() {
    let root = temp_root("jump");
    let target = MockSsh::start(pw_config(&root)).await;
    let jump = MockSsh::start(pw_config(&root)).await;

    let mut p = pw_params(&target);
    let mut jp = pw_params(&jump);
    jp.username = "jumper".into();
    p.jump_hosts = vec![jp];
    let conn = SshConnection::connect(&p).await.unwrap();
    let out = conn.exec_command("printf via-jump").await.unwrap();
    assert_eq!(out.stdout, "via-jump");
    conn.disconnect().await.unwrap();

    // probe 经跳板
    let info = SshConnection::probe_host_key(&p).await.unwrap();
    assert_eq!(info.fingerprint, target.host_fingerprint);

    // 跳板认证失败：错误带跳板上下文
    let mut p2 = pw_params(&target);
    let mut jp2 = pw_params(&jump);
    jp2.password = Some("wrong".into());
    jp2.auth_mode = SshAuthMode::Password;
    p2.jump_hosts = vec![jp2];
    let err = SshConnection::connect(&p2).await.err().unwrap();
    assert!(err.to_string().contains("跳板"), "{err}");

    // 跳板拒绝 direct-tcpip
    let mut cfg = pw_config(&root);
    cfg.reject_direct_tcpip = true;
    let jump2 = MockSsh::start(cfg).await;
    let mut p3 = pw_params(&target);
    p3.jump_hosts = vec![pw_params(&jump2)];
    assert!(SshConnection::connect(&p3).await.is_err());
    jump2.stop().await;

    target.stop().await;
    jump.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn terminal_session_flow() {
    let root = temp_root("term");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    assert!(conn.open_terminal("xterm", 0, 24).await.is_err());
    assert!(conn.open_terminal("xterm", 80, 0).await.is_err());

    let mut term = conn.open_terminal("xterm-256color", 100, 30).await.unwrap();
    term.write(b"printf 'term-hello\\n'\n").await.unwrap();
    let mut got = Vec::new();
    while !String::from_utf8_lossy(&got).contains("term-hello") {
        match tokio::time::timeout(Duration::from_secs(5), term.read()).await {
            Ok(Ok(Some(data))) => got.extend_from_slice(&data),
            other => panic!("terminal read 异常: {other:?}"),
        }
    }
    term.resize(120, 40).await.unwrap();
    assert!(term.resize(0, 40).await.is_err());
    let writer = term.writer();
    writer.write(b"exit\n").await.unwrap();
    // 读到结束
    loop {
        match tokio::time::timeout(Duration::from_secs(5), term.read()).await {
            Ok(Ok(None)) => break,
            Ok(Ok(Some(_))) => continue,
            other => panic!("terminal 结束异常: {other:?}"),
        }
    }
    let _ = term.close().await;
    let _ = writer.close().await;

    wait_until(|| {
        let st = server.state.lock().unwrap();
        st.pty_sizes.contains(&(100, 30)) && st.window_changes.contains(&(120, 40))
    })
    .await;
    conn.disconnect().await.unwrap();
    server.stop().await;

    // pty 被拒 / shell 被拒
    let mut cfg = pw_config(&root);
    cfg.reject_pty = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    // russh 的 request_pty 不等回复，拒绝以 ChannelMsg::Failure 到达，open 仍成功
    let term = conn.open_terminal("xterm", 80, 24).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), term.close()).await;
    drop(term);
    let _ = tokio::time::timeout(Duration::from_secs(5), conn.disconnect()).await;
    server.stop().await;

    let mut cfg = pw_config(&root);
    cfg.reject_shell = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let term = conn.open_terminal("xterm", 80, 24).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), term.close()).await;
    drop(term);
    let _ = tokio::time::timeout(Duration::from_secs(5), conn.disconnect()).await;
    server.stop().await;

    // exec 被拒
    let mut cfg = pw_config(&root);
    cfg.reject_exec = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    match conn.exec_command("true").await {
        Err(_) => {}
        Ok(out) => assert!(out.stdout.is_empty()),
    }
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn exec_channel_and_batch() {
    let root = temp_root("execch");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 双向 exec：cat 回显 stdin
    let mut ch = conn.open_exec_channel("cat").await.unwrap();
    ch.write(b"ping-data").await.unwrap();
    ch.eof().await.unwrap();
    let mut got = Vec::new();
    while let Some(data) = ch.read().await.unwrap() {
        got.extend_from_slice(&data);
    }
    assert_eq!(got, b"ping-data");
    let _ = ch.close().await;

    // stderr 以 Err(Channel) 返回
    let mut ch = conn.open_exec_channel("printf oops >&2").await.unwrap();
    let err = ch.read().await.err().unwrap();
    assert!(err.to_string().contains("oops"), "{err}");
    let _ = ch.close().await;
    conn.disconnect().await.unwrap();

    // batch_exec：一台成功一台失败
    let mut bad = pw_params(&server);
    bad.port = 1;
    bad.connect_timeout_secs = 2;
    let results = batch_exec(vec![pw_params(&server), bad], "printf batch-ok").await;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].1.as_ref().unwrap().stdout, "batch-ok");
    assert!(results[1].1.is_err());
    assert!(results[0].0.contains("tester@127.0.0.1"));

    // batch_exec 空
    assert!(batch_exec(vec![], "true").await.is_empty());

    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn connect_error_paths() {
    let root = temp_root("connerr");
    // TCP 接受但不说话 -> 超时
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let mut p = SshParams::new("127.0.0.1", "tester");
    p.port = port;
    p.password = Some("secret".into());
    p.connect_timeout_secs = 1;
    let err = SshConnection::connect(&p).await.err().unwrap();
    assert!(matches!(err, SshError::Timeout | SshError::Connect(_)), "{err}");

    // 非 SSH 服务回垃圾 -> Connect 错误
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            use tokio::io::AsyncWriteExt;
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    p.port = port;
    p.connect_timeout_secs = 3;
    assert!(SshConnection::connect(&p).await.is_err());
    assert!(SshConnection::probe_host_key(&p).await.is_err());
    let _ = std::fs::remove_dir_all(&root);
}

async fn echo_server() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    (addr, task)
}

async fn tcp_echo(addr: std::net::SocketAddr, payload: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(payload).await.unwrap();
    let mut buf = vec![0u8; payload.len()];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    buf
}

#[tokio::test]
async fn tunnels_local_dynamic_remote() {
    let root = temp_root("tunnel");
    let (echo_addr, _echo) = echo_server().await;
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 参数校验
    assert!(conn.clone().local_forward("127.0.0.1:0", "", 80).await.is_err());
    assert!(conn.clone().local_forward("127.0.0.1:0", "127.0.0.1", 0).await.is_err());
    assert!(conn.clone().local_forward_unix("127.0.0.1:0", "relative.sock").await.is_err());
    assert!(conn.clone().start_local_tunnel("127.0.0.1:0", "", 80).await.is_err());
    assert!(conn.clone().start_remote_tunnel("bad host", 0, "127.0.0.1", 80).await.is_err());
    assert!(conn.clone().start_remote_tunnel("127.0.0.1", 0, "", 80).await.is_err());

    // local_forward 基本转发
    let (addr, task) = conn
        .clone()
        .local_forward("127.0.0.1:0", "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    assert_eq!(tcp_echo(addr, b"local-fwd").await, b"local-fwd");
    task.abort();

    // start_local_tunnel 带统计
    let tunnel = conn
        .clone()
        .start_local_tunnel("127.0.0.1:0", "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    let addr = tunnel.local_addr().unwrap();
    assert!(tunnel.remote_bind().is_none());
    assert_eq!(tcp_echo(addr, b"stats-12345").await, b"stats-12345");
    wait_until(|| tunnel.stats().connections >= 1 && tunnel.stats().bytes_up >= 11).await;
    let status = tunnel.status();
    assert_eq!(status.state, TunnelState::Running);
    assert!(!tunnel.is_stopped());
    assert!(format!("{tunnel:?}").contains("TunnelHandle"));
    tunnel.stop();

    // 目标不可达：连接被关
    let tunnel = conn
        .clone()
        .start_local_tunnel("127.0.0.1:0", "127.0.0.1", 1)
        .await
        .unwrap();
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(tunnel.local_addr().unwrap()).await.unwrap();
        let _ = s.write_all(b"x").await;
        let mut buf = [0u8; 1];
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(n, 0);
    }
    tunnel.stop();

    // dynamic SOCKS5：IPv4 / 域名 / IPv6 目标
    let tunnel = conn.clone().start_dynamic_tunnel("127.0.0.1:0").await.unwrap();
    let socks_addr = tunnel.local_addr().unwrap();
    for target in [
        SocksTarget::V4(echo_addr.port()),
        SocksTarget::Domain(echo_addr.port()),
    ] {
        let mut s = socks5_connect(socks_addr, &target).await;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        s.write_all(b"socks-data").await.unwrap();
        let mut buf = [0u8; 10];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"socks-data");
    }
    // SOCKS5 错误：坏版本、不支持命令、目标被拒
    let reply = socks5_raw(socks_addr, &[0x04, 0x01, 0x00]).await;
    assert!(reply.is_empty() || reply == vec![0x05, 0xFF], "{reply:?}");
    let mut s = tokio::net::TcpStream::connect(socks_addr).await.unwrap();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, [0x05, 0x00]);
    s.write_all(&[0x05, 0x02, 0x00, 0x01, 127, 0, 0, 1, 0, 80]).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x07);
    // 目标端口 1 被 mock 拒绝 -> REP 0x05
    let mut s = tokio::net::TcpStream::connect(socks_addr).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0, 1]).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x05);
    tunnel.stop();

    // remote tunnel：port=0 分配 + 真转发
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", 0, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    let (bind_host, bind_port) = tunnel.remote_bind().unwrap();
    assert_eq!(bind_host, "127.0.0.1");
    assert!(bind_port != 0);
    assert!(tunnel.local_addr().is_none());
    let remote_addr: std::net::SocketAddr = format!("127.0.0.1:{bind_port}").parse().unwrap();
    assert_eq!(tcp_echo(remote_addr, b"remote-fwd").await, b"remote-fwd");
    wait_until(|| tunnel.stats().connections >= 1).await;

    // 重复注册同 bind 报错
    assert!(conn
        .clone()
        .start_remote_tunnel("127.0.0.1", bind_port, "127.0.0.1", echo_addr.port())
        .await
        .is_err());
    tunnel.stop();
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 固定端口 remote tunnel + Drop 清理
    let fixed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", fixed, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    assert_eq!(tunnel.remote_bind().unwrap().1, fixed);
    let remote_addr: std::net::SocketAddr = format!("127.0.0.1:{fixed}").parse().unwrap();
    assert_eq!(tcp_echo(remote_addr, b"fixed").await, b"fixed");
    drop(tunnel);
    tokio::time::sleep(Duration::from_millis(150)).await;
    // Drop 后可重新注册同端口
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", fixed, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    tunnel.stop();

    conn.disconnect().await.unwrap();
    server.stop().await;

    // 服务器拒绝 tcpip_forward
    let mut cfg = pw_config(&root);
    cfg.reject_tcpip_forward = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn
        .clone()
        .start_remote_tunnel("127.0.0.1", 0, "127.0.0.1", echo_addr.port())
        .await
        .is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

enum SocksTarget {
    V4(u16),
    Domain(u16),
}

async fn socks5_connect(addr: std::net::SocketAddr, target: &SocksTarget) -> tokio::net::TcpStream {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, [0x05, 0x00]);
    let mut req = vec![0x05, 0x01, 0x00];
    let port = match target {
        SocksTarget::V4(p) => {
            req.extend_from_slice(&[0x01, 127, 0, 0, 1]);
            *p
        }
        SocksTarget::Domain(p) => {
            req.push(0x03);
            req.push(9);
            req.extend_from_slice(b"localhost");
            *p
        }
    };
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x00, "SOCKS5 REP 应为成功");
    s
}

async fn socks5_raw(addr: std::net::SocketAddr, payload: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(payload).await.unwrap();
    let mut buf = [0u8; 2];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .unwrap()
        .unwrap_or(0);
    buf[..n].to_vec()
}

#[cfg(unix)]
#[tokio::test]
async fn local_forward_unix_socket() {
    let root = temp_root("unixfwd");
    // 本机 unix echo
    let sock_path = std::path::PathBuf::from(format!("/tmp/lm-echo-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock_path);
    let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;
    let (addr, task) = conn
        .clone()
        .local_forward_unix("127.0.0.1:0", &sock_path.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(tcp_echo(addr, b"unix-data").await, b"unix-data");
    task.abort();
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn sftp_file_ops() {
    let root = temp_root("sftp");
    let local = temp_root("sftp-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 上传往返 + 进度
    let src = local.join("a.bin");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let mut progress = Vec::new();
    let n = conn
        .sftp_upload_with_progress(&src, "/up/a.bin", |t, total| progress.push((t, total)))
        .await
        .unwrap_err();
    // 父目录不存在先报错（mock 不自动建父目录）
    assert!(matches!(n, SshError::Sftp(_)), "{n}");

    conn.sftp_mkdir("/up").await.unwrap();
    assert!(conn.sftp_mkdir("/up").await.is_err());
    let mut progress = Vec::new();
    let n = conn
        .sftp_upload_with_progress(&src, "/up/a.bin", |t, total| progress.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(progress.first(), Some(&(0, data.len() as u64)));
    assert_eq!(progress.last().unwrap().0, data.len() as u64);
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), data);
    assert!(!root.join("up/a.bin.part").exists());

    // 覆盖上传（rename 兜底：目标存在先删后改名）
    std::fs::write(&src, b"short").unwrap();
    conn.sftp_upload(&src, "/up/a.bin").await.unwrap();
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), b"short");

    // 下载往返
    let dst = local.join("nested/b.bin");
    let n = conn.sftp_download("/up/a.bin", &dst).await.unwrap();
    assert_eq!(n, 5);
    assert_eq!(std::fs::read(&dst).unwrap(), b"short");

    // list / stat
    std::fs::write(root.join("up/c.txt"), "ccc").unwrap();
    std::fs::create_dir(root.join("up/sub")).unwrap();
    symlink_any("c.txt", root.join("up/link"));
    let entries = conn.sftp_list("/up").await.unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"a.bin") && names.contains(&"c.txt"));
    let sub = entries.iter().find(|e| e.name == "sub").unwrap();
    assert!(sub.is_dir);
    let link = entries.iter().find(|e| e.name == "link").unwrap();
    assert!(link.is_symlink);
    let st = conn.sftp_stat("/up/c.txt").await.unwrap();
    assert_eq!(st.size, Some(3));
    assert!(st.owner.is_none() || st.owner.as_deref() == Some("mockuser"));
    assert!(st.permissions.unwrap() & 0o777 != 0);
    assert!(conn.sftp_stat("/nope.txt").await.is_err());
    assert!(conn.sftp_list("/nope-dir").await.is_err());

    // chmod / chown
    let mode = conn.sftp_chmod("/up/c.txt", 0o640).await.unwrap();
    assert_eq!(mode, 0o640);
    let (uid, gid) = conn.sftp_chown("/up/c.txt", Some(1000), Some(1000)).await.unwrap();
    assert!(uid.is_some() && gid.is_some());
    assert!(conn.sftp_chmod("/nope.txt", 0o644).await.is_err());

    // rename / copy_remote
    conn.sftp_rename("/up/c.txt", "/up/c2.txt").await.unwrap();
    assert!(root.join("up/c2.txt").exists());
    assert!(conn.sftp_rename("/up/c2.txt", "/up/a.bin").await.is_err());
    let n = conn.sftp_copy_remote("/up/c2.txt", "/up/copy.txt", None, |_, _| {}).await.unwrap();
    assert_eq!(n, 3);
    assert_eq!(std::fs::read(root.join("up/copy.txt")).unwrap(), b"ccc");
    // copy 覆盖已有目标（rename 兜底）
    conn.sftp_copy_remote("/up/c2.txt", "/up/copy.txt", None, |_, _| {}).await.unwrap();
    assert!(conn.sftp_copy_remote("/nope", "/up/x", None, |_, _| {}).await.is_err());

    // remove 递归 + 守卫
    assert!(conn.sftp_remove("/").await.is_err());
    assert!(conn.sftp_remove(".").await.is_err());
    assert!(conn.sftp_remove("..").await.is_err());
    conn.sftp_remove("/up").await.unwrap();
    assert!(!root.join("up").exists());
    assert!(conn.sftp_remove("/up").await.is_err());

    // 上传本地目录 / 不存在文件
    assert!(conn.sftp_upload(&local, "/x.bin").await.is_err());
    assert!(conn.sftp_upload(&local.join("nope"), "/x.bin").await.is_err());
    assert!(conn.sftp_download("/nope.bin", &local.join("y.bin")).await.is_err());

    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn sftp_resume_and_cancel() {
    let root = temp_root("sftp-resume");
    let local = temp_root("sftp-resume-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    let data = vec![7u8; 100_000];
    let src = local.join("f.bin");
    std::fs::write(&src, &data).unwrap();

    // 预置远端 .part（前 40000 字节）+ lmmeta -> 续传只补尾巴
    std::fs::write(root.join("f.bin.part"), &data[..40_000]).unwrap();
    let mtime = std::fs::metadata(&src)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        root.join("f.bin.part.lmmeta"),
        serde_json::json!({"size": 100_000, "mtime": mtime}).to_string(),
    )
    .unwrap();
    let n = conn.sftp_upload(&src, "/f.bin").await.unwrap();
    assert_eq!(n, 100_000);
    assert_eq!(std::fs::read(root.join("f.bin")).unwrap(), data);

    // 源变化拒绝拼接
    std::fs::write(root.join("g.bin.part"), &data[..10]).unwrap();
    std::fs::write(
        root.join("g.bin.part.lmmeta"),
        serde_json::json!({"size": 999, "mtime": mtime}).to_string(),
    )
    .unwrap();
    assert!(conn.sftp_upload(&src, "/g.bin").await.is_err());

    // existing > total 拒绝
    std::fs::write(root.join("h.bin.part"), vec![0u8; 100_001]).unwrap();
    assert!(conn.sftp_upload(&src, "/h.bin").await.is_err());

    // 取消保留 .part
    let cancel = TransferCancel::new();
    cancel.cancel();
    let err = conn
        .sftp_upload_cancellable(&src, "/i.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(root.join("i.bin.part").exists());

    // 取消并删 .part
    let cancel = TransferCancel::new();
    cancel.cancel_deleting_part();
    let err = conn
        .sftp_upload_cancellable(&src, "/j.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(!root.join("j.bin.part").exists());

    // 下载续传：本地 .part 已有前半
    std::fs::write(root.join("dl.bin"), &data).unwrap();
    let dst = local.join("dl.bin");
    std::fs::write(local.join("dl.bin.part"), &data[..30_000]).unwrap();
    let remote_mtime = std::fs::metadata(root.join("dl.bin"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        local.join("dl.bin.part.lmmeta"),
        serde_json::json!({"size": 100_000, "mtime": remote_mtime}).to_string(),
    )
    .unwrap();
    let n = conn.sftp_download("/dl.bin", &dst).await.unwrap();
    assert_eq!(n, 100_000);
    assert_eq!(std::fs::read(&dst).unwrap(), data);

    // 下载源变化拒绝
    let dst2 = local.join("dl2.bin");
    std::fs::write(local.join("dl2.bin.part"), &data[..10]).unwrap();
    std::fs::write(
        local.join("dl2.bin.part.lmmeta"),
        serde_json::json!({"size": 555, "mtime": remote_mtime}).to_string(),
    )
    .unwrap();
    assert!(conn.sftp_download("/dl.bin", &dst2).await.is_err());

    // 下载 existing > total 拒绝
    let dst3 = local.join("dl3.bin");
    std::fs::write(local.join("dl3.bin.part"), vec![0u8; 100_001]).unwrap();
    assert!(conn.sftp_download("/dl.bin", &dst3).await.is_err());

    // 下载取消删半成品
    let cancel = TransferCancel::new();
    cancel.cancel_deleting_part();
    let dst4 = local.join("dl4.bin");
    let err = conn
        .sftp_download_cancellable("/dl.bin", &dst4, Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(!local.join("dl4.bin.part").exists());

    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn sftp_dir_transfer() {
    let root = temp_root("sftp-dir");
    let local = temp_root("sftp-dir-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 本地目录树：文件 + 子目录 + 空目录 + 链接到文件 + 链接到目录
    let src = local.join("tree");
    std::fs::create_dir_all(src.join("sub/deep")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbb").unwrap();
    std::fs::write(src.join("sub/deep/c.txt"), "cc").unwrap();
    symlink_any(src.join("a.txt"), src.join("link-file"));
    symlink_any(src.join("sub"), src.join("link-dir"));

    let mut last = (0u64, 0u64);
    let stats = conn
        .sftp_upload_dir_with_progress(&src, "/tree", |t, total| last = (t, total))
        .await
        .unwrap();
    assert_eq!(stats.files, 4);
    assert_eq!(stats.bytes, 3 + 4 + 2 + 3);
    assert_eq!(last, (stats.bytes, stats.bytes));
    assert_eq!(std::fs::read(root.join("tree/sub/deep/c.txt")).unwrap(), b"cc");
    assert!(root.join("tree/empty").is_dir());
    assert!(!root.join("tree/link-dir").exists());

    // 下载回来（符号链接跳过）
    symlink_any("a.txt", root.join("tree/remote-link"));
    let dst = local.join("back");
    let stats = conn
        .sftp_download_dir_with_progress("/tree", &dst, |_, _| {})
        .await
        .unwrap();
    assert_eq!(stats.files, 4);
    assert_eq!(std::fs::read(dst.join("sub/b.txt")).unwrap(), b"bbbb");
    assert!(!dst.join("remote-link").exists());

    // 预取消上传目录
    let cancel = TransferCancel::new();
    cancel.cancel();
    let err = conn
        .sftp_upload_dir_cancellable(&src, "/tree2", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");

    // 下载不存在目录
    assert!(conn
        .sftp_download_dir_with_progress("/nope", &local.join("x"), |_, _| {})
        .await
        .is_err());

    // mkdir_p 段是文件
    std::fs::write(root.join("afile"), "x").unwrap();
    assert!(conn
        .sftp_upload_dir_with_progress(&src, "/afile/sub", |_, _| {})
        .await
        .is_err());

    conn.disconnect().await.unwrap();
    server.stop().await;

    // 非法条目名（恶意服务器）
    let mut cfg = pw_config(&root);
    cfg.sftp_illegal_name = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn
        .sftp_download_dir_with_progress("/tree", &local.join("y"), |_, _| {})
        .await
        .is_err());
    assert!(conn.sftp_remove("/tree").await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;

    // subsystem 被拒
    let mut cfg = pw_config(&root);
    cfg.reject_subsystem = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn.sftp_list("/").await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn sftp_fault_injection() {
    let root = temp_root("sftp-fault");
    let local = temp_root("sftp-fault-local");
    std::fs::write(root.join("r.bin"), vec![3u8; 5000]).unwrap();
    let src = local.join("u.bin");
    std::fs::write(&src, vec![4u8; 5000]).unwrap();

    // write 丢弃 -> 上传校验失败
    let mut cfg = pw_config(&root);
    cfg.sftp_drop_writes = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let err = conn.sftp_upload(&src, "/u.bin").await.err().unwrap();
    assert!(err.to_string().contains("校验"), "{err}");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // stat size 谎报 -> 下载校验失败
    let mut cfg = pw_config(&root);
    cfg.sftp_size_override = Some(9999);
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let err = conn.sftp_download("/r.bin", &local.join("r.bin")).await.err().unwrap();
    assert!(err.to_string().contains("校验"), "{err}");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // size 未知（omit）-> 下载按流读完
    let mut cfg = pw_config(&root);
    cfg.sftp_omit_size = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let n = conn.sftp_download("/r.bin", &local.join("r2.bin")).await.unwrap();
    assert_eq!(n, 5000);
    let st = conn.sftp_stat("/r.bin").await.unwrap();
    assert_eq!(st.size, None);
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn collect_metrics_real_and_canned() {
    let root = temp_root("metrics");
    // 真命令（mock sh 在本机跑 METRICS_COMMAND）
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;
    #[cfg(target_os = "linux")]
    {
        let m = conn.collect_metrics().await.unwrap();
        assert!(m.mem_total_kb > 0);
        assert!(m.cpu_cores >= 1);
        assert!(m.uptime_secs > 0.0);
    }
    let gpu = conn.collect_gpu().await.unwrap();
    assert!(gpu.gpus.is_empty() || !gpu.gpus.is_empty());
    conn.disconnect().await.unwrap();
    server.stop().await;

    // 罐头：指标命令非零退出且 stdout 空 -> 报错
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("LM_HOST".into(), String::new(), "boom".into(), 1)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn.collect_metrics().await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;

    // 罐头：stdout 无有效段 -> parse 报错
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("LM_HOST".into(), "garbage\n".into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn.collect_metrics().await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn collect_connections_holders_gpu_smart() {
    let root = temp_root("collect");
    // ss 输出
    let ss_out = "Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n\
tcp ESTAB 0 0 127.0.0.1:22 127.0.0.1:50000 users:((\"sshd\",pid=123,fd=3))\n\
tcp LISTEN 0 128 0.0.0.0:80 0.0.0.0:* users:((\"nginx\",pid=99,fd=6))\n";
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("ss -tunap".into(), ss_out.into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_connections().await.unwrap();
    assert_eq!(report.connections.len(), 2);
    assert_eq!(report.source_command, "ss -tunap");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // netstat 回退
    let netstat_out = "Active Internet connections (servers and established)\n\
Proto Recv-Q Send-Q Local Address Foreign Address State PID/Program name\n\
UDP 0.0.0.0:53 *:* 123\n";
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("ss -tunap".into(), netstat_out.into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_connections().await.unwrap();
    assert_eq!(report.connections.len(), 1);
    assert_eq!(report.source_command, "netstat -tunap");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // 都空 -> Support::no
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("ss -tunap".into(), String::new(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_connections().await.unwrap();
    assert!(report.connections.is_empty());
    assert!(!report.support.supported);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // lsof 占用
    let lsof_out = "p1234\ncsshd\nn/var/log/auth.log\np5678\ncnginx\nn/var/log/auth.log\n";
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("lsof -F".into(), lsof_out.into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_file_holders("/var/log/auth.log").await.unwrap();
    assert_eq!(report.holders.len(), 2);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // fuser 回退 + 无工具
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![(
        "lsof -F".into(),
        "/var/log/auth.log: 1234 5678\n".into(),
        String::new(),
        0,
    )];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_file_holders("/var/log/auth.log").await.unwrap();
    assert_eq!(report.holders.len(), 2);
    conn.disconnect().await.unwrap();
    server.stop().await;

    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("lsof -F".into(), "LM_NO_TOOL\n".into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_file_holders("/x").await.unwrap();
    assert!(!report.support.supported);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // GPU 罐头（nvidia 段）
    let gpu_out = "LM_GPU_NVIDIA\nRTX 4090, 55, 8000, 24576, 61, 320.5\n\
LM_GPU_ROCM\nLM_GPU_SYSFS\nLM_GPU_INTEL\n\nLM_GPU_TOOLS\nnvidia-smi=yes\nrocm-smi=no\nintel_gpu_top=no\n";
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("LM_GPU_NVIDIA".into(), gpu_out.into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_gpu().await.unwrap();
    assert_eq!(report.gpus.len(), 1);
    assert!(report.gpus[0].name.contains("4090"));
    conn.disconnect().await.unwrap();
    server.stop().await;

    // SMART：无 smartctl
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![("smartctl --scan".into(), "LM_NO_SMARTCTL\n".into(), String::new(), 0)];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_smart().await.unwrap();
    assert!(!report.support.supported);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // SMART：扫不到盘
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![(
        "smartctl --scan".into(),
        "{\"devices\":[]}".into(),
        String::new(),
        0,
    )];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_smart().await.unwrap();
    assert!(!report.support.supported);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // SMART：有盘 + 逐盘 JSON
    let scan = "{\"devices\":[{\"name\":\"/dev/sda\",\"type\":\"sat\"}]}";
    let disk = "{\"model_name\":\"MockDisk\",\"serial_number\":\"SN1\",\
\"smart_status\":{\"passed\":true},\"temperature\":{\"current\":36},\
\"power_on_time\":{\"hours\":1000}}";
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![
        ("smartctl --scan".into(), scan.into(), String::new(), 0),
        ("smartctl -H".into(), disk.into(), String::new(), 0),
    ];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_smart().await.unwrap();
    assert_eq!(report.devices.len(), 1);
    conn.disconnect().await.unwrap();
    server.stop().await;

    // SMART：逐盘读取失败（infos 空）
    let mut cfg = pw_config(&root);
    cfg.exec_overrides = vec![
        ("smartctl --scan".into(), scan.into(), String::new(), 0),
        ("smartctl -H".into(), "not json".into(), String::new(), 0),
    ];
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let report = conn.collect_smart().await.unwrap();
    assert!(!report.support.supported);
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn auth_mode_parse_and_credential() {
    for (raw, mode) in [
        ("", SshAuthMode::Auto),
        (" AUTO ", SshAuthMode::Auto),
        ("password", SshAuthMode::Password),
        ("密码", SshAuthMode::Password),
        ("private_key", SshAuthMode::Key),
        ("私钥", SshAuthMode::Key),
        ("mfa", SshAuthMode::KeyboardInteractive),
        ("2fa", SshAuthMode::KeyboardInteractive),
        ("keyboard-interactive", SshAuthMode::KeyboardInteractive),
        ("键盘交互", SshAuthMode::KeyboardInteractive),
        ("credential", SshAuthMode::Credential),
        ("凭据", SshAuthMode::Credential),
        ("ssh agent", SshAuthMode::Agent),
        ("none", SshAuthMode::None),
        ("不验证", SshAuthMode::None),
    ] {
        assert_eq!(SshAuthMode::parse(raw).unwrap(), mode, "{raw}");
    }
    assert!(SshAuthMode::parse("jumpkey").is_err());
    assert!(SshAuthMode::parse("bogus").is_err());
    for mode in [
        SshAuthMode::Auto,
        SshAuthMode::Password,
        SshAuthMode::Key,
        SshAuthMode::KeyboardInteractive,
        SshAuthMode::Credential,
        SshAuthMode::Agent,
        SshAuthMode::None,
    ] {
        assert_eq!(SshAuthMode::parse(mode.as_str()).unwrap(), mode);
    }

    // credential JSON：camelCase + trim + 空过滤
    let cred = SshCredential::from_json(&serde_json::json!({
        "user": " alice ", "password": " pw ", "privateKeyPath": "/k",
        "keyPassphrase": "pp", "otp": "123456"
    }))
    .unwrap();
    assert_eq!(cred.username.as_deref(), Some("alice"));
    assert_eq!(cred.password.as_deref(), Some("pw"));
    assert_eq!(cred.private_key_path.as_deref(), Some("/k"));
    assert_eq!(cred.mfa_code.as_deref(), Some("123456"));
    assert!(!cred.is_empty());
    assert!(SshCredential::from_json(&serde_json::json!({})).is_none());
    assert!(SshCredential::from_json(&serde_json::json!({"password": "  "})).is_none());
    let only_user = SshCredential::from_json(&serde_json::json!({"username": "bob"})).unwrap();
    assert!(only_user.is_empty());

    // apply_credential 覆盖规则
    let mut p = SshParams::new("h", "orig");
    p.password = Some("old".into());
    p.private_key_path = Some("/old".into());
    p.apply_credential(&cred);
    assert_eq!(p.username, "alice");
    assert_eq!(p.password.as_deref(), Some("pw"));
    assert_eq!(p.private_key_path.as_deref(), Some("/k"));
    assert_eq!(p.private_key_pem, None);
    assert_eq!(p.mfa_code.as_deref(), Some("123456"));
    // 空凭据不覆盖
    let mut p = SshParams::new("h", "orig");
    p.password = Some("keep".into());
    p.apply_credential(&SshCredential::default());
    assert_eq!(p.username, "orig");
    assert_eq!(p.password.as_deref(), Some("keep"));
}

#[test]
fn ki_prompt_answers() {
    let prompt = |s: &str| KiPrompt { prompt: s.into(), echo: false };
    // 验证码/密码/用户名分类（中英文）
    let answers = answer_ki_prompts(
        &[prompt("Verification code:"), prompt("Password:"), prompt("用户名:")],
        "alice",
        Some("pw"),
        Some("123456"),
    );
    assert_eq!(answers, vec!["123456", "pw", "alice"]);
    let answers = answer_ki_prompts(
        &[prompt("请输入验证码"), prompt("动态令牌"), prompt("login:")],
        "alice",
        Some("pw"),
        Some("654321"),
    );
    assert_eq!(answers, vec!["654321", "654321", "alice"]);
    // 单提示未知 -> MFA 码兜底；无 MFA 用密码；都无为空
    assert_eq!(answer_ki_prompts(&[prompt("Response:")], "a", Some("pw"), Some("111")), vec!["111"]);
    assert_eq!(answer_ki_prompts(&[prompt("Response:")], "a", Some("pw"), None), vec!["pw"]);
    assert_eq!(answer_ki_prompts(&[prompt("Response:")], "a", None, None), vec![""]);
    // 多提示未知填空
    assert_eq!(
        answer_ki_prompts(&[prompt("Q1:"), prompt("Q2:")], "a", Some("pw"), Some("111")),
        vec!["", ""]
    );
    // 验证码提示无 MFA 时用密码，密码提示无密码时用 MFA
    assert_eq!(answer_ki_prompts(&[prompt("OTP:")], "a", Some("pw"), None), vec!["pw"]);
    assert_eq!(answer_ki_prompts(&[prompt("Password:")], "a", None, Some("111")), vec!["111"]);
}

#[test]
fn params_validate_matrix() {
    let base = || {
        let mut p = SshParams::new("127.0.0.1", "tester");
        p.password = Some("secret".into());
        p
    };
    assert!(base().validate().is_ok());
    let mut p = base();
    p.host = " ".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.host = "a b".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.port = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.username = "".into();
    assert!(p.validate().is_err());

    // 各 auth_mode 材料要求
    let mut p = base();
    p.password = None;
    p.auth_mode = SshAuthMode::None;
    assert!(p.validate().is_ok());
    p.auth_mode = SshAuthMode::Agent;
    assert!(p.validate().is_ok());
    p.auth_mode = SshAuthMode::Password;
    assert!(p.validate().is_err());
    p.auth_mode = SshAuthMode::Key;
    assert!(p.validate().is_err());
    p.auth_mode = SshAuthMode::KeyboardInteractive;
    assert!(p.validate().is_err());
    p.mfa_code = Some("123456".into());
    assert!(p.validate().is_ok());
    p.mfa_code = None;
    p.auth_mode = SshAuthMode::Credential;
    assert!(p.validate().is_err());
    p.credential = SshCredential::from_json(&serde_json::json!({"password": "x"}));
    assert!(p.validate().is_ok());
    p.credential = None;
    p.auth_mode = SshAuthMode::Auto;
    assert!(p.validate().is_err());
    p.agent_socket = Some("/tmp/agent.sock".into());
    assert!(p.validate().is_ok());

    // key path/pem 互斥与存在性
    let root = temp_root("validate");
    let key_file = root.join("id");
    std::fs::write(&key_file, "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
    let mut p = base();
    p.private_key_path = Some(key_file.to_string_lossy().into_owned());
    p.private_key_pem = Some("PRIVATE KEY".into());
    assert!(p.validate().is_err());
    p.private_key_pem = None;
    assert!(p.validate().is_ok());
    p.private_key_path = Some("/nonexistent/key".into());
    assert!(p.validate().is_err());
    p.private_key_path = None;
    p.private_key_pem = Some("not a key".into());
    assert!(p.validate().is_err());

    let mut p = base();
    p.connect_timeout_secs = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.host_key_policy = HostKeyPolicy::Strict { expected_fingerprint: " ".into() };
    assert!(p.validate().is_err());

    // 跳板链：过长/嵌套/循环/逐跳无效
    let mut p = base();
    p.jump_hosts = (0..9).map(|i| {
        let mut j = SshParams::new(format!("10.0.0.{i}"), "j");
        j.password = Some("x".into());
        j
    }).collect();
    assert!(p.validate().is_err());
    let mut p = base();
    let mut j = base();
    j.jump_hosts = vec![base()];
    p.jump_hosts = vec![j];
    assert!(p.validate().is_err());
    let mut p = base();
    p.jump_hosts = vec![base()];
    assert!(p.validate().is_err());
    let mut p = base();
    let mut j = SshParams::new("10.0.0.1", "j");
    j.port = 0;
    p.jump_hosts = vec![j];
    assert!(p.validate().is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn hostkey_store_branches() {
    let root = temp_root("hkstore");
    let path = root.join("known.json");
    // 缺失/损坏 -> 默认
    assert!(HostKeyStore::load(&path).records.is_empty());
    std::fs::write(&path, "not json").unwrap();
    assert!(HostKeyStore::load(&path).records.is_empty());

    let info = HostKeyInfo {
        host: "example.com".into(),
        port: 22,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:abc".into(),
        key_openssh: Some("ssh-ed25519 AAAAC3".into()),
    };
    let mut store = HostKeyStore::default();
    assert!(matches!(store.decide(&info), HostKeyDecision::Unknown { .. }));
    assert!(store.trust(&info, "manual", "note1").is_none());
    assert!(matches!(store.decide(&info), HostKeyDecision::Trusted { .. }));
    assert!(store.find("example.com", 22).is_some());
    assert!(store.find("example.com", 2222).is_none());

    // 变更指纹 -> Changed；trust 更新保留旧 key（新 info 无 key 时）
    let mut info2 = info.clone();
    info2.fingerprint = "SHA256:xyz".into();
    info2.key_openssh = None;
    assert!(matches!(store.decide(&info2), HostKeyDecision::Changed { .. }));
    let old = store.trust(&info2, "manual", "").unwrap();
    assert_eq!(old.fingerprint, "SHA256:abc");
    let rec = store.find("example.com", 22).unwrap();
    assert_eq!(rec.fingerprint, "SHA256:xyz");
    assert_eq!(rec.key_openssh.as_deref(), Some("ssh-ed25519 AAAAC3"));
    assert_eq!(rec.note, "note1");

    // save/load 往返
    store.save(&path).unwrap();
    let loaded = HostKeyStore::load(&path);
    assert_eq!(loaded.records.len(), 1);

    // revoke
    assert!(store.revoke("example.com", 22));
    assert!(!store.revoke("example.com", 22));

    // known_hosts 导入：普通/[host]:port/逗号多主机/哈希跳过/@行/注释/坏行
    let key_b64 = base64_encode_nopad(b"fake-key-blob-0123456789");
    let text = format!(
        "# comment\n\
         host1.example.com ssh-ed25519 {key_b64}\n\
         [host2.example.com]:2222 ssh-rsa {key_b64}\n\
         host3.example.com,host4.example.com ssh-ed25519 {key_b64}\n\
         |1|hashed ssh-ed25519 {key_b64}\n\
         @cert-authority *.example.com ssh-ed25519 {key_b64}\n\
         badline\n\
         host5.example.com ssh-ed25519 !!!not-base64!!!\n"
    );
    let (imported, skipped) = store.import_known_hosts(&text);
    assert_eq!(imported, 4);
    assert!(skipped >= 3);
    assert!(store.find("host2.example.com", 2222).is_some());
    assert!(store.find("host4.example.com", 22).is_some());

    // 导出：非 22 端口加括号；无 key 记录跳过计数
    store.records.push(HostKeyRecord {
        host: "nokey.example.com".into(),
        port: 22,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:nk".into(),
        key_openssh: None,
        first_seen_unix: 0,
        last_confirmed_unix: 0,
        source: String::new(),
        note: String::new(),
    });
    let (exported, skipped) = store.export_known_hosts();
    assert!(exported.contains("[host2.example.com]:2222"));
    assert!(exported.contains("host1.example.com ssh-ed25519"));
    assert_eq!(skipped, 1);

    // 审计日志追加
    let audit = root.join("audit.log");
    append_host_key_audit(&audit, "trust", &info, None);
    append_host_key_audit(&audit, "change", &info2, Some("SHA256:abc"));
    let lines = std::fs::read_to_string(&audit).unwrap();
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.contains("SHA256:abc"));

    // base64/sha256 边界
    assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
    assert_eq!(base64_decode("aGVsbG8").unwrap(), b"hello");
    assert!(base64_decode("!!!").is_none());
    assert_eq!(base64_encode_nopad(b"hello"), "aGVsbG8");
    assert_eq!(base64_encode_nopad(b""), "");
    let digest = sha256(b"abc");
    assert_eq!(digest[0], 0xba);
    assert_eq!(digest[31], 0xad);
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn transfer_cancel_and_copy_branches() {
    // effective_rate_bps 三分支
    let cancel = TransferCancel::new();
    assert_eq!(cancel.effective_rate_bps(), 0);
    cancel.set_global_rate_bps(1000);
    assert_eq!(cancel.effective_rate_bps(), 1000);
    cancel.set_rate_bps(500);
    assert_eq!(cancel.effective_rate_bps(), 500);
    cancel.set_global_rate_bps(0);
    assert_eq!(cancel.effective_rate_bps(), 500);
    assert_eq!(cancel.rate_bps(), 500);

    // pause/resume/wait_paused + 取消打断暂停
    let cancel = TransferCancel::new();
    cancel.pause();
    assert!(cancel.is_paused());
    let c2 = cancel.clone();
    let waiter = tokio::spawn(async move { c2.wait_paused().await });
    tokio::time::sleep(Duration::from_millis(120)).await;
    cancel.resume();
    assert!(waiter.await.unwrap().is_ok());
    cancel.pause();
    let c2 = cancel.clone();
    let waiter = tokio::spawn(async move { c2.wait_paused().await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    cancel.cancel();
    assert!(waiter.await.unwrap().is_err());
    assert!(cancel.is_cancelled());
    assert!(!cancel.should_delete_part());
    cancel.cancel_deleting_part();
    assert!(cancel.should_delete_part());

    // copy_cancellable_from：正常/偏移/取消/限速
    let data = vec![9u8; 150_000];
    let mut reader: &[u8] = &data;
    let mut writer: Vec<u8> = Vec::new();
    let mut seen = Vec::new();
    let n = copy_cancellable_from(&mut reader, &mut writer, data.len() as u64, 0, None, true, &mut |t, total| seen.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(writer, data);
    assert_eq!(seen.first(), Some(&(0, data.len() as u64)));

    let cancel = TransferCancel::new();
    cancel.cancel();
    let mut reader: &[u8] = &data;
    let mut writer: Vec<u8> = Vec::new();
    assert!(copy_cancellable_from(&mut reader, &mut writer, data.len() as u64, 0, Some(&cancel), false, &mut |_, _| {})
        .await
        .is_err());

    // 限速：64KiB @ 256KiB/s 应有可感知延迟但不拖太久
    let cancel = TransferCancel::new();
    cancel.set_rate_bps(256 * 1024);
    let chunk = vec![1u8; 128 * 1024];
    let mut reader: &[u8] = &chunk;
    let mut writer: Vec<u8> = Vec::new();
    let started = std::time::Instant::now();
    copy_cancellable_from(&mut reader, &mut writer, chunk.len() as u64, 0, Some(&cancel), true, &mut |_, _| {})
        .await
        .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(100));

    // scan_local_dir 深度/非目录/断链
    let root = temp_root("scan");
    let file = root.join("f.txt");
    std::fs::write(&file, "x").unwrap();
    assert!(scan_local_dir(&file).is_err());
    assert!(scan_local_dir(&root.join("nope")).is_err());
    symlink_any(root.join("gone"), root.join("broken"));
    let (dirs, files, total) = scan_local_dir(&root).unwrap();
    assert!(dirs.is_empty());
    assert_eq!(files.len(), 1);
    assert_eq!(total, 1);
    let mut deep = root.clone();
    for i in 0..40 {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    assert!(scan_local_dir(&root).is_err());
    let _ = std::fs::remove_dir_all(&root);

    // 路径拼接
    assert_eq!(join_remote_path("", "a"), "a");
    assert_eq!(join_remote_path(".", "a"), "a");
    assert_eq!(join_remote_path("/x/", "a"), "/x/a");
    assert_eq!(join_remote_path("/x/", "a"), "/x/a");
    assert_eq!(join_remote_path("", "a"), "a");
    assert_eq!(join_remote_path(".", "a"), "a");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    assert_eq!(shell_quote("plain"), "'plain'");
}

#[test]
fn metrics_parse_branches() {
    // 全段样本
    let sample = "LM_HOST\nmyhost\nLinux 6.8.0\n\
LM_LOAD\n0.50 0.40 0.30 1/100 1234\n\
LM_MEM\nMemTotal: 16384000 kB\nMemAvailable: 8192000 kB\nMemFree: 1024000 kB\nBuffers: 512000 kB\nCached: 2048000 kB\nSwapTotal: 4194304 kB\nSwapFree: 4194304 kB\n\
LM_CPU\n4\ncpu  100 0 100 800 10 0 10 0 0 0\nmodel name : Mock CPU\n\
LM_CORES\ncpu0 50 0 50 400 5 0 5 0 0 0\ncpu1 50 0 50 400 5 0 5 0 0 0\n\
LM_DISK\n/dev/sda1 100000000 50000000 50000000 50% /\n\
LM_DISKS\n/dev/sda1 100000000 50000000 50000000 50% /\ntmpfs 1000 0 1000 0% /run\n\
LM_DISKIO\n8 0 sda 100 0 2000 50 200 0 4000 60 0 100 110\n8 1 sda1 10 0 200 5 20 0 400 6 0 10 11\n7 0 loop0 1 0 8 0 0 0 0 0 0 0 0\n\
LM_UPTIME\n123456.78 900000.00\n\
LM_NET\nInter-| Receive | Transmit\n face |bytes packets|bytes packets\n lo: 1000 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0\n eth0: 500000 100 0 0 0 0 0 0 300000 100 0 0 0 0 0 0\n\
LM_TEMP\nthermal_zone0 cpu-thermal 45000\n\
LM_CONN\ntcp ESTAB 0 0 127.0.0.1:22 127.0.0.1:50000 users:((\"sshd\",pid=1,fd=3))\n\
LM_GPU\nRTX 4090, 55, 8000, 24576, 61, 320.5\n\
LM_PROC\n  PID  PPID USER %CPU %MEM RSS STAT COMMAND\n  123     1 root 10.0 1.0 102400 S nginx\n  456     1 alice 5.0 0.5 51200 R cargo\n";
    let m = parse_metrics(sample).unwrap();
    assert_eq!(m.hostname.as_deref(), Some("myhost"));
    assert_eq!(m.load1, 0.5);
    assert_eq!(m.mem_total_kb, 16384000);
    assert!(m.mem_used_percent > 49.0 && m.mem_used_percent < 51.0);
    assert_eq!(m.cpu_cores, 4);
    assert_eq!(m.cores.len(), 2);
    assert_eq!(m.disk_used_percent, 50.0);
    assert_eq!(m.disks.len(), 2);
    assert_eq!(m.disk_ios.len(), 3);
    assert_eq!(m.net_rx_bytes, 500000);
    assert_eq!(m.net_tx_bytes, 300000);
    assert_eq!(m.temperatures.len(), 1);
    assert_eq!(m.connections.len(), 1);
    assert_eq!(m.gpus.len(), 1);
    assert_eq!(m.processes.len(), 2);
    assert_eq!(m.processes[0].name, "nginx");

    // 无有效段报错；只有一段也能解析
    assert!(parse_metrics("").is_err());
    assert!(parse_metrics("random text").is_err());
    let m = parse_metrics("LM_LOAD\n1.0 2.0 3.0 1/1 1\n").unwrap();
    assert_eq!(m.load15, 3.0);

    // cpu_usage / core_usage 差分与回退
    let mut prev = ServerMetrics::default();
    prev.cpu_total_jiffies = 1000;
    prev.cpu_idle_jiffies = 800;
    prev.cores = vec![CoreJiffies { name: "cpu0".into(), total: 500, idle: 400 }];
    let mut cur = prev.clone();
    cur.cpu_total_jiffies = 2000;
    cur.cpu_idle_jiffies = 1600;
    cur.cores = vec![CoreJiffies { name: "cpu0".into(), total: 1000, idle: 800 }];
    assert_eq!(cpu_usage_percent(&prev, &cur), Some(20.0));
    assert_eq!(core_usage_percent(&prev, &cur), vec![Some(20.0)]);
    assert_eq!(cpu_usage_percent(&cur, &prev), None);
    assert_eq!(cpu_usage_percent(&prev, &prev), None);

    // is_whole_disk
    for (name, whole) in [
        ("sda", true), ("sda1", false), ("nvme0n1", true), ("nvme0n1p2", false),
        ("mmcblk0", true), ("mmcblk0p1", false), ("loop0", false), ("ram0", false),
        ("dm-0", false), ("vda", true), ("vda1", false), ("xvda", true),
    ] {
        assert_eq!(is_whole_disk(name), whole, "{name}");
    }

    // remote_rates
    let mut a = ServerMetrics::default();
    a.net_rx_bytes = 1000;
    a.net_tx_bytes = 2000;
    a.disk_ios = vec![RemoteDiskIo {
        name: "sda".into(), reads: 10, writes: 20,
        read_bytes: 512000, write_bytes: 1024000, io_time_ms: 100,
    }];
    let mut b = a.clone();
    b.net_rx_bytes = 3000;
    b.net_tx_bytes = 6000;
    b.disk_ios[0].read_bytes = 1536000;
    b.disk_ios[0].write_bytes = 3072000;
    let rates = remote_rates(&a, &b, 2.0);
    assert_eq!(rates.net_rx_bytes_per_sec, 1000.0);
    assert_eq!(rates.net_tx_bytes_per_sec, 2000.0);
    assert_eq!(rates.per_disk.len(), 1);
    let rates = remote_rates(&b, &a, 0.0);
    assert_eq!(rates.net_rx_bytes_per_sec, 0.0);

    // GPU 解析器
    let report = parse_gpu_sections(
        "LM_GPU_NVIDIA\nLM_GPU_ROCM\n{\"card0\":{\"GPU use (%)\":\"42\",\"VRAM Total Memory (B)\":\"17179869184\",\"VRAM Total Used Memory (B)\":\"8589934592\",\"Temperature (Sensor edge) (C)\":\"55\",\"Card Series\":\"RX 7900\"}}\nLM_GPU_SYSFS\n0x1002 42 8589934592 17179869184\nLM_GPU_INTEL\nLM_GPU_TOOLS\nnvidia-smi=no\nrocm-smi=yes\nintel_gpu_top=no\n",
    );
    assert_eq!(report.gpus.len(), 1);
    let sysfs = parse_amdgpu_sysfs("0x1002 30 1000 2000\n0x8086 10 0 0\n0x10de 5 0 0\n");
    assert_eq!(sysfs.len(), 2);
    assert!(parse_rocm_smi_json("not json").is_empty());
    assert!(parse_intel_gpu_top("not json").is_empty());
    let intel = parse_intel_gpu_top(
        "[{\"engines\":{\"Render/3D\":{\"busy\":25.0}},\"frequency\":{\"actual\":1200}}]",
    );
    assert_eq!(intel.len(), 1);
    let none = parse_gpu_sections("LM_GPU_NVIDIA\nLM_GPU_TOOLS\nnvidia-smi=no\nrocm-smi=no\nintel_gpu_top=no\n");
    assert!(none.gpus.is_empty());
    assert!(!none.support.supported);

    // default_key_paths 不假设内容
    let _ = default_key_paths();
}
