use super::*;

/// JSON/原始流，验证客户端请求构建与响应解析。exec start 走 101 升级。
pub(super) async fn spawn_mock_docker() -> String {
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
pub(super) async fn mock_daemon_full_api() {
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
pub(super) fn compose_args_full_options_and_proxy_bypass() {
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
pub(super) fn layer_aggregator_counts_done_layers() {
    let mut agg = LayerAggregator::default();
    let (cur, tot, done, total) = agg.update("a", "Downloading", 50, 100);
    assert_eq!((cur, tot, done, total), (50, 100, 0, 1));
    let (cur, tot, done, _) = agg.update("a", "Pull complete", 100, 100);
    assert_eq!((cur, tot, done), (100, 100, 1));
}
