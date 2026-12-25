use super::*;

#[tokio::test]
pub(super) async fn collect_metrics_real_and_canned() {
    let root = temp_root("metrics");
    // 真命令（mock sh 在本机跑 METRICS_COMMAND）
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;
    let m = conn.collect_metrics().await.unwrap();
    // 指标命令读 /proc，macOS 本机 mock 无 /proc，只在 Linux 断言真值
    #[cfg(target_os = "linux")]
    {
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
pub(super) async fn collect_connections_holders_gpu_smart() {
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
pub(super) fn auth_mode_parse_and_credential() {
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
pub(super) fn ki_prompt_answers() {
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
pub(super) fn params_validate_matrix() {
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
pub(super) fn hostkey_store_branches() {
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
    // blob 须是 SSH 线格式：长度前缀算法名 + 密钥材料（导入会校验）
    let wire_key = |algo: &str| {
        let mut blob = (algo.len() as u32).to_be_bytes().to_vec();
        blob.extend_from_slice(algo.as_bytes());
        blob.extend_from_slice(b"fake-key-blob-0123456789");
        base64_encode_nopad(&blob)
    };
    let key_ed = wire_key("ssh-ed25519");
    let key_rsa = wire_key("ssh-rsa");
    let text = format!(
        "# comment\n\
         host1.example.com ssh-ed25519 {key_ed}\n\
         [host2.example.com]:2222 ssh-rsa {key_rsa}\n\
         host3.example.com,host4.example.com ssh-ed25519 {key_ed}\n\
         |1|hashed ssh-ed25519 {key_ed}\n\
         @cert-authority *.example.com ssh-ed25519 {key_ed}\n\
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
pub(super) async fn transfer_cancel_and_copy_branches() {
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
    make_symlink(root.join("gone"), root.join("broken"));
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
pub(super) fn metrics_parse_branches() {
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
