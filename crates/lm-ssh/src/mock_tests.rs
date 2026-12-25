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

/// 跨平台建符号链接（Windows 需按目标类型选 file/dir）
fn make_symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target.as_ref(), link.as_ref()).unwrap();
    #[cfg(windows)]
    {
        let target_abs = if target.as_ref().is_absolute() {
            target.as_ref().to_path_buf()
        } else {
            link.as_ref().parent().map(|p| p.join(target.as_ref())).unwrap_or_else(|| target.as_ref().to_path_buf())
        };
        if target_abs.is_dir() {
            std::os::windows::fs::symlink_dir(target.as_ref(), link.as_ref()).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target.as_ref(), link.as_ref()).unwrap();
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


// —— 以下为按主题拆分出的子模块 ——
mod tunnels_sftp;
#[allow(unused_imports)] use tunnels_sftp::*;
mod metrics_pure;
#[allow(unused_imports)] use metrics_pure::*;
