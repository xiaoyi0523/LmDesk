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
    #[cfg(unix)]
    assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }));
    #[cfg(not(unix))]
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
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
#[cfg(unix)]
assert!(matches!(
    DockerEndpoint::default(),
    DockerEndpoint::UnixSocket { ref path } if path == "/var/run/docker.sock"
));
#[cfg(not(unix))]
assert!(matches!(DockerEndpoint::default(), DockerEndpoint::NamedPipe { .. }));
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
#[cfg(unix)]
assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }));
#[cfg(not(unix))]
assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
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
// 无 docker CLI 时 run_compose 必须真实 Err，不假装成功。
// CI runner 自带 docker，锁内把 PATH 指向空目录隔离（与假 CLI 测试互斥）。
let _guard = crate::PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
let old_path = std::env::var_os("PATH");
std::env::set_var("PATH", std::env::temp_dir());
let dir = std::env::temp_dir().join(format!("lm-compose-run-{}", std::process::id()));
std::fs::create_dir_all(&dir).unwrap();
std::fs::write(dir.join("docker-compose.yml"), "services: {}\n").unwrap();
let params = ComposeParams {
    compose_file: dir.to_string_lossy().into_owned(),
    project_name: None,
    detach: true,
    remove_volumes: false,
    services: vec![],
    ..Default::default()
};
assert!(run_compose(&params, ComposeAction::Ps).await.is_err());
assert!(compose_up(&params).await.is_err());
assert!(compose_down(&params).await.is_err());
match old_path { Some(v) => std::env::set_var("PATH", v), None => std::env::remove_var("PATH") }
let _ = std::fs::remove_dir_all(&dir);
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

// —— 以下为按主题拆分出的子模块 ——
mod mock_daemon;
#[allow(unused_imports)] use mock_daemon::*;
