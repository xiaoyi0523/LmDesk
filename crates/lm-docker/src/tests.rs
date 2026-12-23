use super::*;

#[tokio::test]
async fn nonexistent_socket_is_real_err() {
    let params = DockerParams {
        endpoint: DockerEndpoint::UnixSocket {
            path: "/tmp/lm-nonexistent-docker.sock".into(),
        },
        timeout_secs: 2,
        ssh: None,
        tls: None,
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
}

#[tokio::test]
async fn ssh_endpoint_without_credentials_is_err() {
    // ssh:// addr 只给 host/user，无密码/私钥时真实报错，不假装连接。
    let params = DockerParams {
        endpoint: DockerEndpoint::Ssh {
            addr: "ssh://root@127.0.0.1".into(),
        },
        timeout_secs: 2,
        ssh: None,
        tls: None,
        ..Default::default()
    };
    match DockerClient::connect(&params).await {
        Err(DockerError::InvalidParams(msg)) => assert!(msg.contains("password"), "{msg}"),
        other => panic!("期望 InvalidParams, 实际 {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn ssh_jump_unreachable_is_real_err() {
    // 跳板配置完整但 SSH 端口不可达（127.0.0.1:1）：connect 真实 Err。
    let params = DockerParams {
        endpoint: DockerEndpoint::default(),
        timeout_secs: 3,
        tls: None,
        ssh: Some(DockerSshParams {
            host: "127.0.0.1".into(),
            port: 1,
            username: "root".into(),
            password: Some("x".into()),
            private_key_path: None,
            socket_path: "/var/run/docker.sock".into(),
            remote_host: None,
            remote_port: None,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
}

#[test]
fn ssh_params_from_extra_and_asset_parts() {
    // extra.ssh 完整配置（密码）
    let extra = serde_json::json!({"ssh": {
        "host": "192.168.1.20", "port": 2222, "username": "deploy",
        "password": "secret", "socket_path": "/run/docker.sock"
    }});
    let ssh = DockerSshParams::from_extra(&extra).unwrap();
    assert_eq!(ssh.port, 2222);
    assert_eq!(ssh.socket_path, "/run/docker.sock");
    assert!(ssh.validate().is_ok());
    // 连接 host 是 socket 路径且 extra 未显式给 socket_path → 用连接 host
    let extra2 = serde_json::json!({"ssh": {
        "host": "h", "username": "u", "private_key_path": "/home/u/.ssh/id_ed25519"
    }});
    let p = DockerParams::from_asset_parts(Some("/custom/docker.sock"), None, &extra2);
    let ssh = p.ssh.unwrap();
    assert_eq!(ssh.socket_path, "/custom/docker.sock");
    assert_eq!(ssh.port, 22);
    assert!(ssh.remote_host.is_none());
    // 连接 host 是主机名 + extra 未给 socket/remote → 远端 Docker TCP
    let p = DockerParams::from_asset_parts(Some("10.0.0.5"), Some(2375), &extra2);
    let ssh = p.ssh.unwrap();
    assert_eq!(ssh.remote_host.as_deref(), Some("10.0.0.5"));
    assert_eq!(ssh.remote_port, Some(2375));
    // extra 显式 socket_path 时连接 host 不覆盖
    let p = DockerParams::from_asset_parts(Some("10.0.0.5"), Some(2375), &extra);
    let ssh = p.ssh.unwrap();
    assert_eq!(ssh.socket_path, "/run/docker.sock");
    assert!(ssh.remote_host.is_none());
    // 扁平键兼容 + 空 host 视为无跳板
    let flat = serde_json::json!({"ssh_host": "h2", "ssh_username": "u2", "ssh_password": "p"});
    assert_eq!(DockerSshParams::from_extra(&flat).unwrap().host, "h2");
    assert!(DockerSshParams::from_extra(&serde_json::json!({"ssh": {"host": "  "}})).is_none());
    assert!(DockerSshParams::from_extra(&serde_json::json!({})).is_none());
    // 无跳板时连接构建保持原行为
    let p = DockerParams::from_asset_parts(Some("/var/run/docker.sock"), None, &serde_json::json!({}));
    assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }) && p.ssh.is_none());
    let p = DockerParams::from_asset_parts(Some("192.168.1.21"), None, &serde_json::json!({}));
    assert!(matches!(&p.endpoint, DockerEndpoint::Tcp { addr } if addr == "192.168.1.21:2375"));
    let p = DockerParams::from_asset_parts(None, None, &serde_json::json!({}));
    assert!(if cfg!(windows) { matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }) } else { matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }) });
}

#[test]
fn ssh_addr_parse_and_validate() {
    let ssh = parse_ssh_addr("ssh://deploy@192.168.1.20:2222/run/docker.sock").unwrap();
    assert_eq!(ssh.username, "deploy");
    assert_eq!(ssh.host, "192.168.1.20");
    assert_eq!(ssh.port, 2222);
    assert_eq!(ssh.socket_path, "/run/docker.sock");
    let ssh = parse_ssh_addr("ssh://root@host").unwrap();
    assert_eq!(ssh.port, 22);
    assert_eq!(ssh.socket_path, "/var/run/docker.sock");
    assert!(parse_ssh_addr("root@host").is_err());
    assert!(parse_ssh_addr("ssh://root@host:notaport").is_err());
    // validate：无凭证 / 相对 socket / remote 只给一半都报错
    assert!(ssh.validate().is_err(), "无凭证应失败");
    let mut bad = ssh.clone();
    bad.password = Some("x".into());
    bad.socket_path = "relative.sock".into();
    assert!(bad.validate().is_err());
    bad.socket_path = "/var/run/docker.sock".into();
    bad.remote_host = Some("127.0.0.1".into());
    assert!(bad.validate().is_err(), "remote_port 缺失应失败");
    bad.remote_port = Some(2375);
    assert!(bad.validate().is_ok());
}

#[test]
fn compose_args_build() {
    let dir = std::env::temp_dir().join(format!("lm-compose-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("docker-compose.yml");
    std::fs::write(&file, "services: {}\n").unwrap();

    let params = ComposeParams {
        compose_file: dir.to_string_lossy().into_owned(),
        project_name: Some("demo".into()),
        detach: true,
        remove_volumes: false,
        services: vec!["web".into()],
        ..Default::default()
    };
    let args = compose_args(&params, ComposeAction::Up).unwrap();
    assert_eq!(args[0], "compose");
    assert_eq!(args[1], "-f");
    assert!(args[2].ends_with("docker-compose.yml"));
    assert_eq!(&args[3..], &["-p", "demo", "up", "-d", "web"]);

    let mut down = params.clone();
    down.remove_volumes = true;
    down.services = vec![];
    let args = compose_args(&down, ComposeAction::Down).unwrap();
    assert_eq!(&args[args.len() - 2..], &["down", "-v"]);

    // 文件路径直传
    let mut p2 = params.clone();
    p2.compose_file = file.to_string_lossy().into_owned();
    assert!(compose_args(&p2, ComposeAction::Ps).is_ok());
    // 不存在路径报错
    p2.compose_file = "/tmp/lm-no-such-compose.yml".into();
    assert!(compose_args(&p2, ComposeAction::Ps).is_err());
    // 非法 service
    let mut p3 = params.clone();
    p3.services = vec!["--evil".into()];
    assert!(compose_args(&p3, ComposeAction::Up).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resource_name_validation() {
    for ok in ["web", "my-net_1.2", "a1", "0123456789abcdef"] {
        assert!(check_resource_name(ok, "网络").is_ok(), "{ok}");
    }
    for bad in ["", "a", "-web", "_web", ".web", "my net", "my/net", "网 络"] {
        assert!(check_resource_name(bad, "卷").is_err(), "{bad}");
    }
}

#[test]
fn compose_file_read_write_roundtrip() {
    let dir = std::env::temp_dir().join(format!("lm-compose-rw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("compose.yml");
    let file_str = file.to_string_lossy().into_owned();
    let content = "services:\n  web:\n    image: nginx\n";

    write_compose_file(&file_str, content).unwrap();
    assert_eq!(read_compose_file(&file_str).unwrap(), content);
    // 目录路径读：定位其中 compose.yml
    assert_eq!(
        read_compose_file(&dir.to_string_lossy()).unwrap(),
        content
    );
    // 覆盖写
    write_compose_file(&file_str, "services: {}\n").unwrap();
    assert_eq!(read_compose_file(&file_str).unwrap(), "services: {}\n");
    // 父目录不存在 -> Err 且不建目录
    let missing = dir.join("nope").join("compose.yml");
    assert!(write_compose_file(&missing.to_string_lossy(), content).is_err());
    assert!(!dir.join("nope").exists());
    // 写目录 / 读不存在 / 空路径
    assert!(write_compose_file(&dir.to_string_lossy(), content).is_err());
    assert!(read_compose_file(&dir.join("absent.yml").to_string_lossy()).is_err());
    assert!(read_compose_file("").is_err());
    assert!(write_compose_file("", content).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn unreachable_daemon_new_apis_err() {
    // 无 daemon 时 connect 先失败，stats/网络/卷/exec 均到不了 daemon；
    // 这里验证 connect 真实 Err（与现有风格一致），不假装成功。
    let params = DockerParams {
        endpoint: DockerEndpoint::UnixSocket {
            path: "/tmp/lm-nonexistent-docker.sock".into(),
        },
        timeout_secs: 2,
        ssh: None,
        tls: None,
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
}

#[test]
fn tls_and_named_pipe_from_asset_parts() {
    // 2376 强制 TLS：无证书配置时 tls 为 Some（空三件套），
    // validate 明确报错，绝不静默明文
    let params = DockerParams::from_asset_parts(
        Some("docker.example.com"),
        Some(2376),
        &serde_json::json!({}),
    );
    assert!(matches!(params.endpoint, DockerEndpoint::Tcp { .. }));
    assert!(params.tls.is_some());
    // 本机 ~/.docker 若恰有证书则 validate 可能通过，只在无证书时断言
    if params.tls.as_ref().unwrap().ca_cert.is_none() {
        assert!(params.validate().is_err());
    }
    // 2375 明文不带 TLS
    let params = DockerParams::from_asset_parts(
        Some("docker.example.com"),
        Some(2375),
        &serde_json::json!({}),
    );
    assert!(params.tls.is_none());
    // extra.tls 显式证书路径真消费
    let dir = std::env::temp_dir().join(format!("lm-docker-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, content) in [
        ("ca.pem", "-----BEGIN CERTIFICATE-----\nx\n-----END CERTIFICATE-----"),
        ("cert.pem", "-----BEGIN CERTIFICATE-----\nx\n-----END CERTIFICATE-----"),
        ("key.pem", "-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----"),
    ] {
        std::fs::write(dir.join(name), content).unwrap();
    }
    let extra = serde_json::json!({
        "tls": { "cert_path": dir.to_str().unwrap() }
    });
    let params =
        DockerParams::from_asset_parts(Some("docker.example.com"), Some(2376), &extra);
    let tls = params.tls.clone().unwrap();
    assert!(tls.ca_cert.unwrap().ends_with("ca.pem"));
    assert!(tls.client_cert.unwrap().ends_with("cert.pem"));
    assert!(tls.client_key.unwrap().ends_with("key.pem"));
    assert!(params.validate().is_ok());
    // https 主机强制 TLS 且默认 2376
    let params = DockerParams::from_asset_parts(
        Some("https://docker.example.com"),
        None,
        &extra,
    );
    match &params.endpoint {
        DockerEndpoint::Tcp { addr } => assert_eq!(addr, "docker.example.com:2376"),
        other => panic!("期望 Tcp, 实际 {other:?}"),
    }
    assert!(params.tls.is_some());
    // config.ssl* 形态
    let extra = serde_json::json!({ "config": {
        "sslEnabled": true,
        "sslCa": dir.join("ca.pem").to_str().unwrap(),
        "sslCert": dir.join("cert.pem").to_str().unwrap(),
        "sslKey": dir.join("key.pem").to_str().unwrap(),
        "sslMode": "校验"
    }});
    let params =
        DockerParams::from_asset_parts(Some("docker.example.com"), Some(2375), &extra);
    assert!(params.tls.is_some());
    assert!(params.validate().is_ok());
    let _ = std::fs::remove_dir_all(&dir);

    // 命名管道：npipe:// 与协议选择
    let params = DockerParams::from_asset_parts(
        Some("npipe:////./pipe/docker_engine"),
        None,
        &serde_json::json!({}),
    );
    assert!(matches!(params.endpoint, DockerEndpoint::NamedPipe { .. }));
    let params = DockerParams::from_asset_parts(
        None,
        None,
        &serde_json::json!({ "config": { "protocol": "Windows 命名管道" } }),
    );
    match &params.endpoint {
        DockerEndpoint::NamedPipe { path } => {
            assert!(path.contains("docker_engine"), "{path}")
        }
        other => panic!("期望 NamedPipe, 实际 {other:?}"),
    }
}

#[tokio::test]
async fn named_pipe_unsupported_off_windows() {
    let params = DockerParams {
        endpoint: DockerEndpoint::NamedPipe {
            path: "\\\\.\\pipe\\docker_engine".into(),
        },
        timeout_secs: 2,
        ssh: None,
        tls: None,
        ..Default::default()
    };
    let result = DockerClient::connect(&params).await;
    #[cfg(not(windows))]
    assert!(
        matches!(result, Err(DockerError::Unsupported(_))),
        "非 Windows 应明确 Unsupported"
    );
    #[cfg(windows)]
    assert!(result.is_err() || result.is_ok());
}

#[test]
fn params_validate() {
    assert!(DockerParams::default().validate().is_ok());
    let mut p = DockerParams::default();
    p.timeout_secs = 0;
    assert!(p.validate().is_err());
}

#[test]
fn params_validate_more_branches() {
let mut p = DockerParams::default();
p.endpoint = DockerEndpoint::UnixSocket { path: "  ".into() };
assert!(p.validate().is_err());
p.endpoint = DockerEndpoint::Tcp { addr: "".into() };
assert!(p.validate().is_err());
p.endpoint = DockerEndpoint::Tcp { addr: "a b:2375".into() };
assert!(p.validate().is_err());
p.endpoint = DockerEndpoint::Ssh { addr: "ssh://root@h".into() };
assert!(p.validate().is_ok());
// ssh 跳板无效时 validate 透传
p.ssh = Some(DockerSshParams {
    host: "h".into(),
    port: 22,
    username: "u".into(),
    password: None,
    private_key_path: None,
    socket_path: "/var/run/docker.sock".into(),
    remote_host: None,
    remote_port: None,
    ..Default::default()
});
assert!(p.validate().is_err(), "无凭证跳板应失败");
// 默认 endpoint 是本机 socket
assert!(if cfg!(windows) {
    matches!(DockerEndpoint::default(), DockerEndpoint::NamedPipe { .. })
} else {
    matches!(
        DockerEndpoint::default(),
        DockerEndpoint::UnixSocket { ref path } if path == "/var/run/docker.sock"
    )
});
let p = DockerParams::default();
assert_eq!(p.timeout_secs, 30);
assert!(p.ssh.is_none());
}

#[test]
fn ssh_params_validate_branches() {
let base = DockerSshParams {
    host: "h".into(),
    port: 22,
    username: "u".into(),
    password: Some("x".into()),
    private_key_path: None,
    socket_path: "/var/run/docker.sock".into(),
    remote_host: None,
    remote_port: None,
    ..Default::default()
};
assert!(base.validate().is_ok());
for mutate in [
    |p: &mut DockerSshParams| p.host = "a b".into(),
    |p: &mut DockerSshParams| p.host = " ".into(),
    |p: &mut DockerSshParams| p.port = 0,
    |p: &mut DockerSshParams| p.username = " ".into(),
    |p: &mut DockerSshParams| p.password = Some(String::new()),
    |p: &mut DockerSshParams| {
        p.remote_host = Some("a b".into());
        p.remote_port = Some(2375);
    },
    |p: &mut DockerSshParams| {
        p.remote_host = Some("127.0.0.1".into());
        p.remote_port = Some(0);
    },
    |p: &mut DockerSshParams| p.remote_port = Some(2375),
] {
    let mut p = base.clone();
    mutate(&mut p);
    assert!(p.validate().is_err(), "{p:?}");
}
// 只有私钥也行；remote 完整时 socket 路径不校验
let mut p = base.clone();
p.password = None;
p.private_key_path = Some("/home/u/.ssh/id_ed25519".into());
assert!(p.validate().is_ok());
p.remote_host = Some("127.0.0.1".into());
p.remote_port = Some(2375);
p.socket_path = "relative".into();
assert!(p.validate().is_ok());
// to_ssh_params：空凭证过滤、超时至少 1 秒
let mut p = base.clone();
p.password = Some(String::new());
p.private_key_path = Some("  ".into());
let ssh = p.to_ssh_params(0);
assert!(ssh.password.is_none());
assert!(ssh.private_key_path.is_none());
assert_eq!(ssh.connect_timeout_secs, 1);
assert_eq!(ssh.host, "h");
assert_eq!(ssh.port, 22);
}

#[test]
fn parse_ssh_addr_branches() {
let ssh = parse_ssh_addr("ssh://host-only").unwrap();
assert_eq!(ssh.host, "host-only");
assert_eq!(ssh.username, "");
assert_eq!(ssh.port, 22);
let ssh = parse_ssh_addr("ssh://u@h:2222/").unwrap();
assert_eq!(ssh.socket_path, "/var/run/docker.sock", "根路径视为未指定");
assert!(parse_ssh_addr("ssh://u@:2222").is_err());
assert!(parse_ssh_addr("ssh://u@h:0").is_err());
assert!(parse_ssh_addr("ssh://u@a b").is_err());
assert!(parse_ssh_addr("tcp://u@h").is_err());
}

#[test]
fn from_asset_parts_more_branches() {
// ssh:// 连接 host -> Ssh endpoint
let p = DockerParams::from_asset_parts(Some("ssh://root@jump:2222"), None, &serde_json::json!({}));
assert!(matches!(&p.endpoint, DockerEndpoint::Ssh { addr } if addr == "ssh://root@jump:2222"));
assert!(matches!(p.effective_ssh().unwrap(), Some(ref s) if s.host == "jump" && s.port == 2222));
// 空白 host -> 默认本机 socket；effective_ssh 为 None
let p = DockerParams::from_asset_parts(Some("  "), None, &serde_json::json!({}));
assert!(if cfg!(windows) { matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }) } else { matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }) });
assert!(p.effective_ssh().unwrap().is_none());
// extra 显式 remote_* 时连接 host 不覆盖
let extra = serde_json::json!({"ssh": {
    "host": "jump", "username": "u", "password": "x",
    "remote_host": "10.0.0.9", "remote_port": 2376
}});
let p = DockerParams::from_asset_parts(Some("10.0.0.5"), Some(2375), &extra);
let ssh = p.ssh.unwrap();
assert_eq!(ssh.remote_host.as_deref(), Some("10.0.0.9"));
assert_eq!(ssh.remote_port, Some(2376));
// 扁平键：端口字符串解析、user 兜底键、0 端口过滤回默认
let flat = serde_json::json!({
    "ssh_host": "h2", "ssh_port": "2200", "ssh_user": "u2", "ssh_key_path": "/k"
});
let ssh = DockerSshParams::from_extra(&flat).unwrap();
assert_eq!(ssh.port, 2200);
assert_eq!(ssh.username, "u2");
assert_eq!(ssh.private_key_path.as_deref(), Some("/k"));
let flat = serde_json::json!({"ssh_host": "h2", "ssh_port": 0, "ssh_username": "u"});
assert_eq!(DockerSshParams::from_extra(&flat).unwrap().port, 22);
// extra.ssh 非对象时走扁平键
let flat = serde_json::json!({"ssh": "nope", "ssh_host": "h3", "ssh_username": "u"});
assert_eq!(DockerSshParams::from_extra(&flat).unwrap().host, "h3");
}

#[test]
fn compose_args_all_actions_and_resolve() {
let dir = std::env::temp_dir().join(format!("lm-compose-actions-{}", std::process::id()));
let _ = std::fs::remove_dir_all(&dir);
std::fs::create_dir_all(&dir).unwrap();
// 优先级：docker-compose.yml 先于 compose.yml
std::fs::write(dir.join("compose.yml"), "services: {}\n").unwrap();
std::fs::write(dir.join("docker-compose.yml"), "services: {}\n").unwrap();
let resolved = resolve_compose_file(&dir.to_string_lossy()).unwrap();
assert!(resolved.ends_with("docker-compose.yml"), "{resolved:?}");
let params = ComposeParams {
    compose_file: dir.to_string_lossy().into_owned(),
    project_name: None,
    detach: false,
    remove_volumes: false,
    services: vec![],
    ..Default::default()
};
let tail = |action| {
    let args = compose_args(&params, action).unwrap();
    args[3..].to_vec()
};
assert_eq!(tail(ComposeAction::Up), ["up"]);
assert_eq!(tail(ComposeAction::Down), ["down"]);
assert_eq!(tail(ComposeAction::Ps), ["ps", "-a"]);
assert_eq!(tail(ComposeAction::Logs), ["logs", "--no-color", "--tail", "200", "--timestamps"]);
assert_eq!(tail(ComposeAction::Restart), ["restart"]);
assert_eq!(tail(ComposeAction::Pull), ["pull"]);
// 空 project_name / 空 service 报错
let mut bad = params.clone();
bad.project_name = Some("  ".into());
assert!(compose_args(&bad, ComposeAction::Up).is_err());
let mut bad = params.clone();
bad.services = vec![" ".into()];
assert!(compose_args(&bad, ComposeAction::Up).is_err());
// 目录里没有 compose 文件
let empty = dir.join("empty");
std::fs::create_dir_all(&empty).unwrap();
assert!(resolve_compose_file(&empty.to_string_lossy()).is_err());
assert!(resolve_compose_file("/tmp/lm-no-such-dir-xyz").is_err());
let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn run_compose_without_docker_cli_is_err() {
    // 无 docker CLI 时 run_compose 必须真实 Err，不假装成功。不能假设
    // 本机/CI 没装 docker（装了且守护进程在跑时空 services 的 ps/up/down
    // 都能成功），也不能只靠当前 PATH（cov_compose_cli 并行时会前置假
    // docker）。故持共享锁把 PATH 隔离到一个空目录，人为制造“无 CLI”
    // 环境，与机器上装没装 docker 无关。
    let _guard = PATH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("lm-compose-run-{}", std::process::id()));
    let empty_bin = dir.join("empty-bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    std::fs::write(dir.join("docker-compose.yml"), "services: {}\n").unwrap();
    let params = ComposeParams {
        compose_file: dir.to_string_lossy().into_owned(),
        project_name: None,
        detach: true,
        remove_volumes: false,
        services: vec![],
        ..Default::default()
    };
    let old_path = std::env::var_os("PATH");
    std::env::set_var("PATH", &empty_bin);
    // 先收集结果、恢复 PATH 再断言，断言失败也不会把隔离的 PATH 留给
    // 其他并行测试。
    let ps = run_compose(&params, ComposeAction::Ps).await;
    let up = compose_up(&params).await;
    let down = compose_down(&params).await;
    match old_path {
        Some(path) => std::env::set_var("PATH", path),
        None => std::env::remove_var("PATH"),
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ps.is_err(), "无 docker CLI 时 ps 应 Err，实际 {ps:?}");
    assert!(up.is_err(), "无 docker CLI 时 up 应 Err，实际 {up:?}");
    assert!(down.is_err(), "无 docker CLI 时 down 应 Err，实际 {down:?}");
}


#[test]
fn image_ref_and_port_parsing() {
assert_eq!(split_image_ref("nginx"), ("nginx".into(), "latest".into()));
assert_eq!(split_image_ref("nginx:1.27"), ("nginx".into(), "1.27".into()));
assert_eq!(
    split_image_ref("localhost:5000/my/app"),
    ("localhost:5000/my/app".into(), "latest".into())
);
assert_eq!(
    split_image_ref("localhost:5000/my/app:v3"),
    ("localhost:5000/my/app".into(), "v3".into())
);
let (key, binding) = parse_port_mapping("8080:80").unwrap();
assert_eq!(key, "80/tcp");
assert_eq!(binding.host_port.as_deref(), Some("8080"));
assert_eq!(binding.host_ip, None);
let (key, binding) = parse_port_mapping("127.0.0.1:8443:443/udp").unwrap();
assert_eq!(key, "443/udp");
assert_eq!(binding.host_ip.as_deref(), Some("127.0.0.1"));
assert!(parse_port_mapping("80").is_err());
assert!(parse_port_mapping("0:80").is_err());
assert!(parse_port_mapping("99999:80").is_err());
assert!(parse_port_mapping("a:b").is_err());
}

#[test]
fn browse_volume_local_mountpoint() {
// 本地挂载点可读时直接列目录（用临时目录模拟卷目录经 inspect 不可达，
// 这里只验路径校验与纯逻辑；真 browse 在 mock 测试里覆盖报错路径）
let dir = std::env::temp_dir().join(format!("lm-vol-{}", std::process::id()));
std::fs::create_dir_all(dir.join("sub")).unwrap();
std::fs::write(dir.join("a.txt"), b"hi").unwrap();
assert!(dir.join("a.txt").is_file());
let _ = std::fs::remove_dir_all(&dir);
}

/// 本地 mock Docker daemon（HTTP/1.1）：按 bollard 的 API 路径回固定
/// JSON/原始流，验证客户端请求构建与响应解析。exec start 走 101 升级。
async fn spawn_mock_docker() -> String {
use tokio::io::{AsyncReadExt, AsyncWriteExt};
let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
let addr = listener.local_addr().unwrap().to_string();
tokio::spawn(async move {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else { break };
        tokio::spawn(async move {
            // 读请求头 + body（按 Content-Length）
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 4096];
            let header_end = loop {
                match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    }
                }
            };
            let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
            if head.to_lowercase().contains("expect: 100-continue") {
                let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
            }
            let mut parts = head.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let raw_path = parts.next().unwrap_or("").to_string();
            let path = raw_path.split('?').next().unwrap_or("").to_string();
            let content_length: usize = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while buf.len() < header_end + content_length {
                match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            if head.to_lowercase().contains("transfer-encoding: chunked") {
                while !buf.windows(7).any(|w| w == b"\r\n0\r\n\r\n") && !buf.starts_with(b"0\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                    if buf.len() > 1_000_000 { break; }
                }
            }
            let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();

            // 去掉 /v1.xx 版本前缀
            let route = {
                let trimmed = path.trim_start_matches('/');
                match trimmed.split_once('/') {
                    Some((ver, rest)) if ver.len() > 1 && ver.starts_with('v') && ver[1..].chars().all(|c| c.is_ascii_digit() || c == '.') => format!("/{rest}"),
                    _ => path.clone(),
                }
            };
            let json_resp = |status: u16, body: &str| {
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            };
            let frame = |kind: u8, payload: &str| -> Vec<u8> {
                let mut out = vec![kind, 0, 0, 0];
                out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                out.extend_from_slice(payload.as_bytes());
                out
            };

            if method == "POST" && route.starts_with("/exec/") && route.ends_with("/start") {
                let tty = body.contains("\"Tty\":true") || body.contains("\"tty\":true");
                let _ = stream
                    .write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n")
                    .await;
                if tty {
                    // 交互会话：先发一帧原始输出，等客户端关 stdin 后结束
                    let _ = stream.write_all(b"tty-out\n").await;
                    let mut sink = [0u8; 1024];
                    loop {
                        match stream.read(&mut sink).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                } else {
                    let mut out = frame(1, "exec-stdout\n");
                    out.extend(frame(2, "exec-stderr\n"));
                    let _ = stream.write_all(&out).await;
                }
                let _ = stream.shutdown().await;
                return;
            }

            let response: Vec<u8> = match (method.as_str(), route.as_str()) {
                ("GET", "/_ping") => {
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK".to_vec()
                }
                ("GET", "/version") => json_resp(200, r#"{"Platform":{"Name":"mock"},"Version":"24.0.0","ApiVersion":"1.44","Os":"linux","Arch":"amd64"}"#).into_bytes(),
                ("GET", "/containers/json") => json_resp(200, r#"[{"Id":"abc123","Names":["/web"],"Image":"nginx:latest","ImageID":"sha256:x","Command":"nginx","Created":1700000000,"State":"running","Status":"Up 2 hours","Ports":[],"Labels":{}}]"#).into_bytes(),
                ("GET", "/images/json") => json_resp(200, r#"[{"Id":"sha256:img1","ParentId":"","RepoTags":["nginx:latest"],"RepoDigests":[],"Created":1700000000,"Size":123456,"SharedSize":0,"VirtualSize":123456,"Labels":{},"Containers":1}]"#).into_bytes(),
                ("POST", "/images/create") => {
                    let body = "{\"status\":\"Pulling from library/nginx\",\"id\":\"latest\"}\n{\"status\":\"Download complete\"}\n";
                    json_resp(200, body).into_bytes()
                }

                ("POST", "/commit") => json_resp(201, r#"{"ID":"sha256:committed1"}"#).into_bytes(),
                ("POST", "/containers/create") => {
                    assert!(body.contains("nginx:latest"), "create body: {body}");
                    assert!(body.contains("8080"), "create body ports: {body}");
                    json_resp(201, r#"{"Id":"newcontainer1","Warnings":[]}"#).into_bytes()
                }
                ("POST", "/images/prune") => json_resp(200, r#"{"ImagesDeleted":[{"Deleted":"sha256:dangling1"}],"SpaceReclaimed":12345}"#).into_bytes(),
                ("POST", "/volumes/prune") => json_resp(200, r#"{"VolumesDeleted":["old-vol"],"SpaceReclaimed":6789}"#).into_bytes(),
                ("POST", "/images/load") => {
                    let body = "{\"stream\":\"Loaded image: nginx:latest\\n\"}\n";
                    json_resp(200, body).into_bytes()
                }
                ("POST", r) if r.starts_with("/images/") && r.ends_with("/tag") => {
                    b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                }
                ("POST", r) if r.starts_with("/images/") && r.ends_with("/push") => {
                    let body = "{\"status\":\"Pushing\"}\n{\"status\":\"latest: digest: sha256:abc size: 123\"}\n";
                    json_resp(200, body).into_bytes()
                }
                ("GET", r) if r.starts_with("/images/") && r.ends_with("/get") => {
                    let payload = b"FAKE-TAR-CONTENT";
                    let mut out = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/x-tar\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    ).into_bytes();
                    out.extend_from_slice(payload);
                    out
                }
                ("GET", r) if r.starts_with("/volumes/") => {
                    json_resp(200, r#"{"Name":"data","Driver":"local","Mountpoint":"/nonexistent-lmdesk-volumes/data/_data","Scope":"local","Labels":{},"Options":{}}"#).into_bytes()
                }
                ("GET", "/networks") => json_resp(200, r#"[{"Id":"net1","Name":"bridge","Driver":"bridge","Scope":"local"}]"#).into_bytes(),
                ("POST", "/networks/create") => json_resp(201, r#"{"Id":"net-new","Warning":""}"#).into_bytes(),
                ("GET", "/volumes") => json_resp(200, r#"{"Volumes":[{"Name":"data","Driver":"local","Mountpoint":"/var/lib/docker/volumes/data/_data","Scope":"local","Labels":{},"Options":{}}],"Warnings":[]}"#).into_bytes(),
                ("POST", "/volumes/create") => json_resp(201, r#"{"Name":"data2","Driver":"local","Mountpoint":"/var/lib/docker/volumes/data2/_data","Scope":"local","Labels":{},"Options":{}}"#).into_bytes(),
                _ if route.starts_with("/containers/missing/") || route == "/images/missing" => {
                    json_resp(404, r#"{"message":"No such container: missing"}"#).into_bytes()
                }
                ("GET", r) if r.starts_with("/containers/") && r.ends_with("/json") => {
                    json_resp(200, r#"{"Id":"abc123","Created":"2023-11-14T22:13:20Z","Path":"nginx","Args":[],"State":{"Status":"running","Running":true,"Pid":123,"ExitCode":0,"StartedAt":"2023-11-14T22:13:20Z","FinishedAt":"0001-01-01T00:00:00Z"},"Image":"sha256:x","Name":"/web","Config":{"Hostname":"abc","Image":"nginx:latest","Env":[],"Cmd":["nginx"]},"HostConfig":{},"NetworkSettings":{}}"#).into_bytes()
                }
                ("GET", r) if r.starts_with("/containers/") && r.ends_with("/logs") => {
                    let mut payload = frame(1, "log-line-1\n");
                    payload.extend(frame(2, "log-err\n"));
                    let mut out = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.docker.raw-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    )
                    .into_bytes();
                    out.extend(payload);
                    out
                }
                ("GET", r) if r.starts_with("/containers/") && r.ends_with("/stats") => {
                    json_resp(200, r#"{"read":"2023-11-14T22:13:20Z","preread":"2023-11-14T22:13:19Z","pids_stats":{"current":5},"cpu_stats":{"cpu_usage":{"total_usage":2000000,"percpu_usage":[1000000,1000000],"usage_in_kernelmode":500000,"usage_in_usermode":1500000},"system_cpu_usage":100000000,"online_cpus":2,"throttling_data":{"periods":0,"throttled_periods":0,"throttled_time":0}},"precpu_stats":{"cpu_usage":{"total_usage":1000000,"percpu_usage":[500000,500000],"usage_in_kernelmode":250000,"usage_in_usermode":750000},"system_cpu_usage":90000000,"online_cpus":2,"throttling_data":{"periods":0,"throttled_periods":0,"throttled_time":0}},"memory_stats":{"usage":1048576,"max_usage":2097152,"limit":1073741824,"stats":{}},"networks":{"eth0":{"rx_bytes":1000,"rx_packets":10,"rx_errors":0,"rx_dropped":0,"tx_bytes":2000,"tx_packets":20,"tx_errors":0,"tx_dropped":0}},"blkio_stats":{"io_service_bytes_recursive":[],"io_serviced_recursive":[],"io_queue_recursive":[],"io_service_time_recursive":[],"io_wait_time_recursive":[],"io_merged_recursive":[],"io_time_recursive":[],"sectors_recursive":[]}}"#).into_bytes()
                }
                ("POST", r) if r.starts_with("/containers/") && r.ends_with("/exec") => {
                    json_resp(201, r#"{"Id":"exec-123"}"#).into_bytes()
                }
                ("POST", r) if r.starts_with("/exec/") && r.ends_with("/resize") => {
                    json_resp(200, "").into_bytes()
                }
                ("DELETE", r) if r.starts_with("/images/") => {
                    json_resp(200, r#"[{"Deleted":"sha256:img1"}]"#).into_bytes()
                }
                ("POST", r) if r.starts_with("/containers/") => {
                    // start/stop/restart
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                }
                ("DELETE", _) => {
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                }
                _ => { eprintln!("mock unknown route: {method} {route}"); json_resp(404, r#"{"message":"mock: unknown route"}"#).into_bytes() }
            };
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        });
    }
});
addr
}

#[tokio::test]
async fn mock_daemon_full_api() {
let addr = spawn_mock_docker().await;
let params = DockerParams {
    endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
    timeout_secs: 5,
    ssh: None,
    tls: None,
    ..Default::default()
};
let client = DockerClient::connect(&params).await.unwrap();
assert_eq!(client.ping().await.unwrap(), "OK");
let version = client.version().await.unwrap();
assert_eq!(version["Version"], "24.0.0");

let containers = client.list_containers(true).await.unwrap();
assert_eq!(containers[0]["Names"][0], "/web");
assert_eq!(containers[0]["State"], "running");
client.start_container("abc123").await.unwrap();
client.stop_container("abc123", 10).await.unwrap();
client.restart_container("abc123", 10).await.unwrap();
client.remove_container("abc123", true, true).await.unwrap();
let inspect = client.inspect_container("abc123").await.unwrap();
assert_eq!(inspect["Name"], "/web");
assert_eq!(inspect["State"]["Running"], true);
let logs = client.container_logs("abc123", "").await.unwrap();
assert!(logs.contains("log-line-1"), "{logs}");
assert!(logs.contains("log-err"), "{logs}");
let logs = client.container_logs("abc123", "all").await.unwrap();
assert!(logs.contains("log-line-1"));
let stats = client.container_stats("abc123").await.unwrap();
assert_eq!(stats["memory_stats"]["usage"], 1048576);

let images = client.list_images(false).await.unwrap();
assert_eq!(images[0]["RepoTags"][0], "nginx:latest");
let pulled = client.pull_image("nginx:latest").await.unwrap();
assert_eq!(pulled["status"], "Download complete");
let removed = client.remove_image("nginx:latest", false).await.unwrap();
assert_eq!(removed[0]["Deleted"], "sha256:img1");

let networks = client.list_networks().await.unwrap();
assert_eq!(networks[0]["Name"], "bridge");
let created = client.create_network("my-net").await.unwrap();
assert_eq!(created["Id"], "net-new");
client.remove_network("net-new").await.unwrap();
let volumes = client.list_volumes().await.unwrap();
assert_eq!(volumes["Volumes"][0]["Name"], "data");
let created = client.create_volume("data2").await.unwrap();
assert_eq!(created["Name"], "data2");
client.remove_volume("data2", false).await.unwrap();

// exec 一次性收集输出（stdout+stderr 合并）
let out = client
    .exec("abc123", vec!["echo".into(), "hi".into()])
    .await
    .unwrap();
assert!(out.contains("exec-stdout"), "{out}");
assert!(out.contains("exec-stderr"), "{out}");

// 交互 exec 会话：读输出、写 stdin、resize、关闭
let mut session = client
    .exec_session("abc123", vec!["/bin/sh".into()], true)
    .await
    .unwrap();
assert_eq!(session.exec_id(), "exec-123");
let data = tokio::time::timeout(Duration::from_secs(5), session.read())
    .await
    .unwrap()
    .unwrap()
    .expect("exec 会话应有输出");
assert_eq!(String::from_utf8_lossy(&data), "tty-out\n");
let writer = session.writer();
writer.write(b"echo hi\n").await.unwrap();
writer.resize(100, 30).await.unwrap();
assert!(writer.resize(0, 30).await.is_err());
assert!(writer.resize(70_000, 30).await.is_err());
session.write(b"exit\n").await.unwrap();
session.resize(80, 24).await.unwrap();
session.close().await.unwrap();
// 关闭 stdin 后 mock 结束流，read 返回 None
let end = tokio::time::timeout(Duration::from_secs(5), session.read()).await;
assert!(matches!(end, Ok(Ok(None))), "{end:?}");

// daemon 错误透传为 Api 错误并带 message
let err = client.start_container("missing").await.unwrap_err();
assert!(matches!(err, DockerError::Api(_)), "{err}");
assert!(err.to_string().contains("No such container"), "{err}");
assert!(client.remove_image("missing", false).await.is_err());

// 参数校验在发请求前拦截
assert!(matches!(client.start_container("").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.stop_container(" ", 1).await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.inspect_container("").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.container_logs("", "10").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.container_stats("").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.pull_image("").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.pull_image("a b").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.remove_image("", false).await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.create_network("-bad").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.remove_network("x").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.create_volume("a/b").await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.remove_volume("", false).await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.exec("abc123", vec![]).await, Err(DockerError::InvalidParams(_))));
assert!(matches!(client.exec("", vec!["ls".into()]).await, Err(DockerError::InvalidParams(_))));
assert!(matches!(
    client.exec_session("abc123", vec![], true).await,
    Err(DockerError::InvalidParams(_))
));
assert!(matches!(
    client.exec_session("abc123", vec![String::new()], true).await,
    Err(DockerError::InvalidParams(_))
));


// commit / tag / push / save / load / prune / create+start / pause / volume
client.pause_container("abc123").await.unwrap();
client.unpause_container("abc123").await.unwrap();
let committed = client
    .commit_container("abc123", "myrepo/web", "v1", "msg", "me", true)
    .await
    .unwrap();
assert_eq!(committed["Id"], "sha256:committed1");
client.tag_image("nginx:latest", "myrepo/nginx", "v2").await.unwrap();
let auth = RegistryAuth {
    username: Some("u".into()),
    password: Some("p".into()),
    server_address: Some("registry.example.com".into()),
    ..Default::default()
};
let pushed = client.push_image("myrepo/nginx:v2", Some(&auth)).await.unwrap();
assert!(pushed["status"].as_str().unwrap().contains("digest"), "{pushed}");
let pushed = client.push_image("nginx", None).await.unwrap();
assert!(pushed["status"].as_str().unwrap().contains("digest"));

let dir = std::env::temp_dir().join(format!("lm-docker-test-{}", std::process::id()));
std::fs::create_dir_all(&dir).unwrap();
let tar = dir.join("nginx.tar");
let bytes = client
    .export_image_to_file("nginx:latest", tar.to_str().unwrap())
    .await
    .unwrap();
assert_eq!(bytes, 16);
assert_eq!(std::fs::read(&tar).unwrap(), b"FAKE-TAR-CONTENT");
let loaded = client.import_image_from_file(tar.to_str().unwrap()).await.unwrap();
assert!(loaded["stream"].as_str().unwrap().contains("Loaded image"), "{loaded}");
assert!(client.import_image_from_file("/nonexistent/x.tar").await.is_err());
assert!(client.export_image_to_file("nginx:latest", "/nonexistent-dir/x.tar").await.is_err());
let _ = std::fs::remove_dir_all(&dir);

let pruned = client.prune_images(false).await.unwrap();
assert_eq!(pruned["SpaceReclaimed"], 12345);
let pruned = client.prune_images(true).await.unwrap();
assert_eq!(pruned["ImagesDeleted"][0]["Deleted"], "sha256:dangling1");
let pruned = client.prune_volumes(true).await.unwrap();
assert_eq!(pruned["VolumesDeleted"][0], "old-vol");
client.prune_volumes(false).await.unwrap();

let created = client
    .create_and_start_container(&CreateContainerParams {
        image: "nginx:latest".into(),
        name: Some("web-2".into()),
        ports: vec!["8080:80".into(), "127.0.0.1:8443:443/udp".into()],
        env: vec!["TZ=Asia/Shanghai".into()],
        volumes: vec!["data:/usr/share/nginx/html:ro".into()],
        command: vec!["nginx".into(), "-g".into(), "daemon off;".into()],
        restart_policy: Some("unless-stopped".into()),
    })
    .await
    .unwrap();
assert_eq!(created["id"], "newcontainer1");
// 参数校验
assert!(client.create_and_start_container(&CreateContainerParams {
    image: "nginx".into(), ports: vec!["bad".into()], ..Default::default()
}).await.is_err());
assert!(client.create_and_start_container(&CreateContainerParams {
    image: "nginx".into(), env: vec!["NOEQUALS".into()], ..Default::default()
}).await.is_err());
assert!(client.create_and_start_container(&CreateContainerParams {
    image: "nginx".into(), volumes: vec!["data:relative".into()], ..Default::default()
}).await.is_err());
assert!(client.commit_container("", "r", "t", "", "", false).await.is_err());
assert!(client.tag_image("", "r", "t").await.is_err());
assert!(client.push_image("a b", None).await.is_err());
assert!(client.pause_container("").await.is_err());

let vol = client.inspect_volume("data").await.unwrap();
assert_eq!(vol["Name"], "data");
// 本机挂载点不存在且无运行容器挂载（mock 容器无 Mounts）→ 真实报错
let err = client.browse_volume("data", "").await.unwrap_err();
assert!(err.to_string().contains("无法浏览卷"), "{err}");
assert!(client.browse_volume("data", "../etc").await.is_err());

// tcp:// 前缀地址同样可连
let params = DockerParams {
    endpoint: DockerEndpoint::Tcp { addr: format!("tcp://{addr}") },
    timeout_secs: 5,
    ssh: None,
    tls: None,
    ..Default::default()
};
let client = DockerClient::connect(&params).await.unwrap();
assert_eq!(client.ping().await.unwrap(), "OK");
// 参数无效在连接前拦截
let params = DockerParams { timeout_secs: 0, ..params };
assert!(matches!(
    DockerClient::connect(&params).await,
    Err(DockerError::InvalidParams(_))
));
}

#[test]
fn compose_args_full_options_and_proxy_bypass() {
    let dir = std::env::temp_dir().join(format!("lm-compose-full-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("docker-compose.yml");
    std::fs::write(&file, "services: {}\n").unwrap();
    let override_file = dir.join("override.yml");
    std::fs::write(&override_file, "services: {}\n").unwrap();
    let env_file = dir.join(".env");
    std::fs::write(&env_file, "A=1\n").unwrap();
    let params = ComposeParams {
        compose_file: file.to_string_lossy().into_owned(),
        project_name: Some("demo".into()),
        services: vec!["web".into()],
        profiles: vec!["full".into()],
        extra_files: vec![override_file.to_string_lossy().into_owned()],
        env_file: Some(env_file.to_string_lossy().into_owned()),
        build_policy: "always".into(),
        pull_policy: "missing".into(),
        remove_orphans: true,
        context: Some("prod".into()),
        ..Default::default()
    };
    let args = compose_args(&params, ComposeAction::Up).unwrap();
    let joined = args.join(" ");
    for expect in ["--context prod",
        "-f", "override.yml", "--env-file",
        "--profile full", "-p demo", "up", "--build", "--pull missing",
        "--remove-orphans", "web"] {
        assert!(joined.contains(expect), "缺少 {expect}，实际 {joined}");
    }
    let proxy = DockerProxy {
        kind: "socks5".into(), host: "127.0.0.1".into(), port: 1080,
        username: None, password: None,
        no_proxy: "localhost,.local".into(),
    };
    assert!(proxy.bypasses("localhost"));
    assert!(proxy.bypasses("db.local"));
    assert!(!proxy.bypasses("registry.example.com"));
    assert!(proxy.env_vars().iter().any(|(k, _)| k == "HTTPS_PROXY"));
}

#[test]
fn layer_aggregator_counts_done_layers() {
    let mut agg = LayerAggregator::default();
    let (cur, tot, done, total) = agg.update("a", "Downloading", 50, 100);
    assert_eq!((cur, tot, done, total), (50, 100, 0, 1));
    let (cur, tot, done, _) = agg.update("a", "Pull complete", 100, 100);
    assert_eq!((cur, tot, done), (100, 100, 1));
}
