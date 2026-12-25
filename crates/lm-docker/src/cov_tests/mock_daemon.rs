use super::*;

// ---------------------------------------------------------------------------
// mock Docker daemon（std 线程，单请求一连接）
// ---------------------------------------------------------------------------


#[derive(Default, Clone)]
pub(super) struct MockCfg {
    pub(super) mountpoint: String,
    pub(super) load_error: bool,
    pub(super) stats_mode: u8, // 0 正常 1 空流 2 慢
    pub(super) pull_empty: bool,
}

#[derive(Default)]
pub(super) struct MockState {
    pub(super) inspect_counts: StdMap<String, usize>,
    pub(super) last_exec_cmd: String,
}

pub(super) fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 0, 0, 0];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub(super) fn http_resp(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

pub(super) fn json_resp(status: u16, body: &str) -> Vec<u8> {
    http_resp(status, "application/json", body.as_bytes())
}

pub(super) const CONTAINER_INSPECT: &str = r#"{"Id":"abc123","Created":"2023-11-14T22:13:20Z","Path":"nginx","Args":[],"State":{"Status":"running","Running":true,"Pid":123,"ExitCode":0,"Health":{"Status":"healthy"}},"Image":"sha256:old","Name":"/web","Config":{"Hostname":"abc","Image":"nginx:1","Env":["A=1"],"Cmd":["nginx"],"Labels":{}},"HostConfig":{"PortBindings":{"80/tcp":[{"HostIp":"","HostPort":"8080"}]},"Binds":["data:/data:ro"],"RestartPolicy":{"Name":"always"},"Memory":1073741824,"NanoCpus":1500000000,"CpuShares":512},"NetworkSettings":{}}"#;

pub(super) fn mock_route(
    cfg: &MockCfg,
    state: &StdMutex<MockState>,
    method: &str,
    route: &str,
    query: &str,
    body: &str,
) -> Vec<u8> {
    let seg: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    match (method, seg.as_slice()) {
        ("GET", ["_ping"]) => http_resp(200, "text/plain", b"OK"),
        ("GET", ["version"]) => json_resp(200, r#"{"Version":"24.0.0","ApiVersion":"1.44","Os":"linux","Arch":"amd64"}"#),
        ("GET", ["containers", "json"]) => {
            if query.contains("label") {
                json_resp(200, r#"[{"Id":"helper1","Names":["/helper"],"Image":"busybox","State":"running","Labels":{"lmdesk.helper":"volume"},"Mounts":[]},{"Id":"helper2","Names":["/helper2"],"Image":"busybox","State":"exited","Labels":{"lmdesk.helper":"volume"},"Mounts":[]}]"#)
            } else {
                json_resp(200, r#"[
                  {"Id":"abc1234567890","Names":["/web"],"Image":"nginx:1","State":"running","Status":"Up","Ports":[{"PublicPort":8080,"PrivatePort":80,"Type":"tcp"}],"Labels":{"com.docker.compose.project":"proj","com.docker.compose.service":"web"},"NetworkSettings":{"Networks":{"bridge":{}}},"Mounts":[{"Name":"data","Destination":"/data"}]},
                  {"Id":"def456","Names":["/db"],"Image":"pg","State":"exited","Status":"Exited","Ports":[],"Labels":{},"Mounts":[{"Source":"/host/dir","Destination":"/mnt"}]}
                ]"#)
            }
        }
        ("GET", ["images", "json"]) => json_resp(200, r#"[{"Id":"sha256:img1","RepoTags":["nginx:latest"],"Created":1700000000,"Size":123}]"#),
        ("POST", ["images", "create"]) => {
            if query.contains("errpull") {
                json_resp(200, "{\"status\":\"Pulling\",\"id\":\"layer1\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"error\":\"pull failed\"}\n")
            } else if cfg.pull_empty {
                json_resp(200, "")
            } else {
                json_resp(200, "{\"status\":\"Downloading\",\"id\":\"layer1\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"status\":\"Pull complete\",\"id\":\"layer1\",\"progressDetail\":{\"current\":100,\"total\":100}}\n{\"status\":\"Download complete\"}\n")
            }
        }
        ("POST", ["commit"]) => json_resp(201, r#"{"ID":"sha256:committed1"}"#),
        ("POST", ["containers", "create"]) => {
            if body.contains("failcreate") {
                json_resp(500, r#"{"message":"create failed"}"#)
            } else if body.contains("badhealth") {
                json_resp(201, r#"{"Id":"unhealthy1","Warnings":[]}"#)
            } else if body.contains("exitedimg") {
                json_resp(201, r#"{"Id":"exited1","Warnings":[]}"#)
            } else if body.contains("startingimg") {
                json_resp(201, r#"{"Id":"starting1","Warnings":[]}"#)
            } else {
                json_resp(201, r#"{"Id":"newcontainer1","Warnings":["warn"]}"#)
            }
        }
        ("POST", ["images", "prune"]) => json_resp(200, r#"{"ImagesDeleted":[],"SpaceReclaimed":1}"#),
        ("POST", ["volumes", "prune"]) => json_resp(200, r#"{"VolumesDeleted":[],"SpaceReclaimed":2}"#),
        ("POST", ["images", "load"]) => {
            if cfg.load_error {
                json_resp(200, "{\"error\":\"load failed\"}\n")
            } else {
                json_resp(200, "{\"stream\":\"Loaded image: nginx:latest\\n\",\"status\":\"ok\",\"id\":\"sha256:x\"}\n")
            }
        }
        ("POST", ["build"]) => {
            if query.contains("badbuild") {
                json_resp(200, "{\"stream\":\"Step 1/2\\n\"}\n{\"error\":\"build failed\"}\n")
            } else {
                json_resp(200, "{\"stream\":\"Step 1/2 : FROM busybox\\n\"}\n{\"stream\":\"Successfully built abc\\n\"}\n{\"aux\":{\"ID\":\"sha256:built1\"}}\n")
            }
        }
        ("POST", ["networks", "create"]) => json_resp(201, r#"{"Id":"net-new","Warning":""}"#),
        ("GET", ["networks"]) => json_resp(200, r#"[{"Id":"net1","Name":"bridge","Driver":"bridge","Scope":"local","Labels":{},"Options":{},"CreatedAt":"2023-11-14T22:13:20Z"}]"#),
        ("GET", ["volumes"]) => json_resp(200, r#"{"Volumes":[{"Name":"data","Driver":"local","Mountpoint":"/nonexistent/data","Scope":"local","Labels":{},"Options":{},"CreatedAt":"2023-11-14T22:13:20Z"}],"Warnings":[]}"#),
        ("POST", ["volumes", "create"]) => json_resp(201, r#"{"Name":"newvol","Driver":"local","Mountpoint":"/nonexistent/newvol","Scope":"local","Labels":{},"Options":{},"CreatedAt":"2023-11-14T22:13:20Z"}"#),
        ("GET", ["volumes", name]) => {
            if *name == "localvol" {
                json_resp(200, &serde_json::json!({"Name":"localvol","Driver":"local","Mountpoint":cfg.mountpoint,"Scope":"local","Labels":{},"Options":{},"CreatedAt":"2023-11-14T22:13:20Z"}).to_string())
            } else if matches!(*name, "data" | "existingvol" | "orphanvol") {
                json_resp(200, &format!(r#"{{"Name":"{name}","Driver":"local","Mountpoint":"/nonexistent-lmdesk/{name}","Scope":"local","Labels":{{}},"Options":{{}},"CreatedAt":"2023-11-14T22:13:20Z"}}"#))
            } else {
                json_resp(404, r#"{"message":"no such volume"}"#)
            }
        }
        ("GET", ["images", rest @ ..]) if rest.last() == Some(&"json") => {
            json_resp(200, r#"{"Id":"sha256:newimage","RepoTags":["nginx:2"]}"#)
        }
        ("GET", ["images", rest @ ..]) if rest.last() == Some(&"get") => {
            http_resp(200, "application/x-tar", b"FAKE-TAR-CONTENT")
        }
        ("POST", ["images", rest @ ..]) if rest.last() == Some(&"tag") => {
            http_resp(201, "text/plain", b"")
        }
        ("POST", ["images", rest @ ..]) if rest.last() == Some(&"push") => {
            if route.contains("errpush") {
                json_resp(200, "{\"status\":\"layer1: Pushing\",\"progressDetail\":{\"current\":10,\"total\":100}}\n{\"error\":\"push failed\"}\n")
            } else {
                json_resp(200, "{\"status\":\"layer1: Pushing\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"status\":\"latest: digest: sha256:abc size: 123\"}\n")
            }
        }
        ("DELETE", ["images", ..]) => json_resp(200, r#"[{"Deleted":"sha256:img1"}]"#),
        ("GET", ["containers", id, "json"]) => {
            let mut st = state.lock().unwrap();
            let count = st.inspect_counts.entry(id.to_string()).or_insert(0);
            *count += 1;
            let count = *count;
            drop(st);
            match *id {
                "unhealthy1" => json_resp(200, &CONTAINER_INSPECT.replace("\"healthy\"", "\"unhealthy\"")),
                "exited1" => json_resp(200, &CONTAINER_INSPECT.replace("\"Running\":true", "\"Running\":false")),
                "starting1" if count < 2 => {
                    json_resp(200, &CONTAINER_INSPECT.replace("\"healthy\"", "\"starting\""))
                }
                "missing" => json_resp(404, r#"{"message":"No such container: missing"}"#),
                _ => json_resp(200, CONTAINER_INSPECT),
            }
        }
        ("GET", ["containers", _, "logs"]) => {
            let mut payload = frame(1, b"2023-11-14T22:13:20.000000000Z log-line-1\n2023-11-14T22:13:21.000000000Z ERROR something\nplain line\n");
            payload.extend(frame(2, b"2023-11-14T22:13:22.000000000Z log-err\n"));
            http_resp(200, "application/vnd.docker.raw-stream", &payload)
        }
        ("GET", ["containers", _, "stats"]) => match cfg.stats_mode {
            1 => http_resp(200, "application/json", b""),
            2 => {
                std::thread::sleep(std::time::Duration::from_secs(3));
                json_resp(200, r#"{"read":"2023-11-14T22:13:20Z","cpu_stats":{},"memory_stats":{"usage":1}}"#)
            }
            _ => json_resp(200, r#"{"read":"2023-11-14T22:13:20Z","preread":"2023-11-14T22:13:19Z","pids_stats":{"current":5},"cpu_stats":{"cpu_usage":{"total_usage":2000000},"system_cpu_usage":100000000,"online_cpus":2},"precpu_stats":{"cpu_usage":{"total_usage":1000000},"system_cpu_usage":90000000,"online_cpus":2},"memory_stats":{"usage":1048576,"limit":1073741824},"networks":{},"blkio_stats":{}}"#),
        },
        ("GET", ["containers", _, "archive"]) => {
            let tar = tar_pack(&[("file.txt".into(), b"hello".to_vec()), ("dir/inner.txt".into(), b"world".to_vec())]);
            http_resp(200, "application/x-tar", &tar)
        }
        ("PUT", ["containers", _, "archive"]) => http_resp(200, "text/plain", b""),
        ("POST", ["containers", _, "exec"]) => {
            state.lock().unwrap().last_exec_cmd = body.to_string();
            json_resp(201, r#"{"Id":"exec-123"}"#)
        }
        ("POST", ["containers", _, "rename"]) => {
            if query.contains("taken") {
                json_resp(409, r#"{"message":"name already in use"}"#)
            } else {
                http_resp(204, "text/plain", b"")
            }
        }
        ("POST", ["containers", _, "update"]) => json_resp(200, r#"{"Warnings":[]}"#),
        ("POST", ["exec", _, "resize"]) => http_resp(200, "text/plain", b""),
        ("POST", ["containers", id, _]) => {
            if *id == "missing" {
                json_resp(404, r#"{"message":"No such container: missing"}"#)
            } else {
                http_resp(204, "text/plain", b"")
            }
        }
        ("DELETE", _) => http_resp(204, "text/plain", b""),
        _ => json_resp(404, r#"{"message":"mock: unknown route"}"#),
    }
}

pub(super) fn spawn_mock(cfg: MockCfg) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = StdArc::new(cfg);
    let state = StdArc::new(StdMutex::new(MockState::default()));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let cfg = cfg.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let mut buf: Vec<u8> = Vec::new();
                let mut chunk = [0u8; 8192];
                let header_end = loop {
                    match stream.read(&mut chunk) {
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
                    let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                }
                let mut parts = head.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let raw_path = parts.next().unwrap_or("").to_string();
                let (path, query) = match raw_path.split_once('?') {
                    Some((p, q)) => (p.to_string(), q.to_string()),
                    None => (raw_path.clone(), String::new()),
                };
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
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                if head.to_lowercase().contains("transfer-encoding: chunked") {
                    while !buf.windows(7).any(|w| w == b"\r\n0\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                        if buf.len() > 2_000_000 {
                            break;
                        }
                    }
                }
                let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
                let route = {
                    let trimmed = path.trim_start_matches('/');
                    match trimmed.split_once('/') {
                        Some((ver, rest))
                            if ver.len() > 1
                                && ver.starts_with('v')
                                && ver[1..].chars().all(|c| c.is_ascii_digit() || c == '.') =>
                        {
                            format!("/{rest}")
                        }
                        _ => path.clone(),
                    }
                };
                if method == "POST" && route.starts_with("/exec/") && route.ends_with("/start") {
                    let tty = body.contains("\"Tty\":true") || body.contains("\"tty\":true");
                    let _ = stream.write_all(
                        b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n",
                    );
                    if tty {
                        let _ = stream.write_all(b"tty-out\n");
                        let mut sink = [0u8; 1024];
                        loop {
                            match stream.read(&mut sink) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {}
                            }
                        }
                    } else if state.lock().unwrap().last_exec_cmd.contains("print0") {
                        let payload = frame(1, b"./a.txt\0./subdir\0");
                        let _ = stream.write_all(&payload);
                    } else if state.lock().unwrap().last_exec_cmd.contains("stat -c") {
                        let payload = frame(1, b"a.txt\0f\0" );
                        let mut payload = payload;
                        payload.extend(frame(1, b"5\0" ));
                        // 拼完整四字段（分帧也应被合并读出）
                        let full = frame(1, "a.txt\0f\0" .as_bytes());
                        let _ = full;
                        let mut out = frame(1, b"a.txt\0f\0");
                        out.extend(frame(1, b"5\0"));
                        out.extend(frame(1, b"1700000000\0"));
                        out.extend(frame(1, b"subdir\0d\0"));
                        out.extend(frame(1, b"4096\0"));
                        out.extend(frame(1, b"1700000001\0"));
                        let _ = payload;
                        let _ = stream.write_all(&out);
                    } else {
                        let mut out = frame(1, b"exec-stdout\n");
                        out.extend(frame(2, b"exec-stderr\n"));
                        let _ = stream.write_all(&out);
                    }
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
                let response = mock_route(&cfg, &state, &method, &route, &query, &body);
                let _ = stream.write_all(&response);
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    addr
}

pub(super) async fn mock_client(cfg: MockCfg) -> DockerClient {
    let addr = spawn_mock(cfg);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 5,
        ..Default::default()
    };
    DockerClient::connect(&params).await.unwrap()
}

#[tokio::test]
pub(super) async fn cov_mock_advanced() {
    let dir = tmp_dir("advanced");
    let mountpoint = dir.join("vol");
    std::fs::create_dir_all(mountpoint.join("subdir")).unwrap();
    std::fs::write(mountpoint.join("a.txt"), b"hi").unwrap();
    std::fs::write(mountpoint.join("subdir/b.txt"), b"yo").unwrap();
    let client = mock_client(MockCfg {
        mountpoint: mountpoint.to_string_lossy().into_owned(),
        ..Default::default()
    })
    .await;
    // update_resources 全重启策略
    for policy in ["", "no", "always", "unless-stopped", "on-failure"] {
        let limits = ResourceLimits {
            memory_bytes: 1073741824,
            cpus: 1.5,
            cpu_shares: 512,
            restart_policy: policy.into(),
        };
        let r = client.update_resources("abc123", &limits).await.unwrap();
        assert_eq!(r["verified"], json!(true), "{policy}");
    }
    assert!(client.update_resources("", &ResourceLimits::default()).await.is_err());
    assert!(client
        .update_resources("abc123", &ResourceLimits { memory_bytes: 1, ..Default::default() })
        .await
        .is_err());
    // inspect_image_id
    assert_eq!(client.inspect_image_id("nginx:2").await.unwrap(), "sha256:newimage");
    assert!(client.inspect_image_id("").await.is_err());
    // update_container_recoverable 成功（starting→healthy）
    let r = client.update_container_recoverable("abc123", "startingimg:2", 5).await.unwrap();
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(r["new_container_id"], json!("starting1"));
    // 健康检查失败回滚
    let r = client.update_container_recoverable("abc123", "badhealth:2", 1).await.unwrap();
    assert_eq!(r["ok"], json!(false));
    assert_eq!(r["rolled_back"], json!(true));
    // 新容器已退出回滚
    let r = client.update_container_recoverable("abc123", "exitedimg:2", 1).await.unwrap();
    assert_eq!(r["ok"], json!(false));
    // 重建失败恢复
    assert!(client.update_container_recoverable("abc123", "failcreate:2", 1).await.is_err());
    // build
    let r = client.build_image("FROM busybox\n", "myimg:latest", &[("app.txt".into(), b"hi".to_vec())], None).await.unwrap();
    assert_eq!(r["image_id"], json!("sha256:built1"));
    let auth = RegistryAuth {
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    let progress = StdArc::new(StdMutex::new(0usize));
    let progress2 = progress.clone();
    let r = client
        .build_image_progress(
            "FROM busybox\n",
            "myimg:latest",
            &[],
            Some(&auth),
            None,
            Some(StdArc::new(move |_| *progress2.lock().unwrap() += 1)),
        )
        .await
        .unwrap();
    assert!(r["log"].as_str().unwrap().contains("Successfully built"));
    assert!(*progress.lock().unwrap() > 0);
    assert!(client.build_image("", "myimg", &[], None).await.is_err());
    assert!(client.build_image("FROM x", "bad tag", &[], None).await.is_err());
    assert!(client
        .build_image("FROM x", "myimg", &[("../evil".into(), vec![])], None)
        .await
        .is_err());
    assert!(client.build_image("FROM x", "badbuild:latest", &[], None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .build_image_progress("FROM x", "myimg", &[], None, Some(cancel), None)
        .await
        .is_err());
    // container files/download/upload
    let r = client.container_files("abc123", "/data").await.unwrap();
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    assert!(client.container_files("abc123", "relative").await.is_err());
    assert!(client.container_files("", "/data").await.is_err());
    let local_tar = dir.join("download.tar");
    let n = client.container_download("abc123", "/data", &local_tar.to_string_lossy()).await.unwrap();
    assert!(n > 0);
    assert!(client.container_download("abc123", "relative", "/tmp/x.tar").await.is_err());
    let upload = dir.join("upload.txt");
    std::fs::write(&upload, b"upload-content").unwrap();
    let n = client.container_upload("abc123", &upload.to_string_lossy(), "/data").await.unwrap();
    assert_eq!(n, 14);
    assert!(client.container_upload("abc123", &upload.to_string_lossy(), "relative").await.is_err());
    assert!(client.container_upload("abc123", "/tmp/lmdesk-no-upload.txt", "/data").await.is_err());
    // multi logs
    let lines = client.multi_container_logs(&["abc123".into(), "def456".into()], "", "").await.unwrap();
    assert!(lines.len() >= 6);
    let lines = client.multi_container_logs(&["abc123".into()], "10", "error").await.unwrap();
    assert_eq!(lines.len(), 1);
    assert!(client.multi_container_logs(&[], "", "").await.is_err());
    assert!(client
        .multi_container_logs(&vec!["x".to_string(); 33], "", "")
        .await
        .is_err());
    assert!(client.multi_container_logs(&["".into()], "", "").await.is_err());
    // browse_volume 本地挂载点 / exec / helper
    let r = client.browse_volume("localvol", "").await.unwrap();
    assert_eq!(r["via"], json!("mountpoint"));
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    let r = client.browse_volume("localvol", "subdir").await.unwrap();
    assert_eq!(r["entries"].as_array().unwrap().len(), 1);
    let r = client.browse_volume("data", "").await.unwrap();
    assert!(r["via"].as_str().unwrap().starts_with("exec:"), "{r}");
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    let r = client.browse_volume("orphanvol", "").await.unwrap();
    assert_eq!(r["via"], json!("helper"), "{r}");
    assert!(client.browse_volume("data", "../etc").await.is_err());
    assert!(client.browse_volume("-bad", "").await.is_err());
    // list_dir_nul 空目录（exec 返回 find 结果恒定，这里只验正常路径已覆盖）
    let entries = client.list_dir_nul("abc123", "/data").await.unwrap();
    assert_eq!(entries.len(), 2);
    // volume backup/restore
    let backup = dir.join("backup.tar");
    let r = client.volume_backup("data", &backup.to_string_lossy(), "").await.unwrap();
    assert_eq!(r["entries"], json!(2));
    assert_eq!(r["in_use"], json!(["web"]));
    let backup2 = dir.join("backup2.tar");
    let progress = StdArc::new(StdMutex::new(0usize));
    let progress2 = progress.clone();
    client
        .volume_backup_progress(
            "orphanvol",
            &backup2.to_string_lossy(),
            "busybox:latest",
            None,
            Some(StdArc::new(move |_| *progress2.lock().unwrap() += 1)),
        )
        .await
        .unwrap();
    assert!(*progress.lock().unwrap() > 0);
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .volume_backup_progress("data", &dir.join("b3.tar").to_string_lossy(), "", Some(cancel), None)
        .await
        .is_err());
    assert!(client.volume_backup("-bad", "/tmp/x.tar", "").await.is_err());
    let r = client.volume_restore(&backup.to_string_lossy(), "restoredvol", "").await.unwrap();
    assert_eq!(r["verified"], json!(true), "{r}");
    assert!(client.volume_restore(&backup.to_string_lossy(), "existingvol", "").await.is_err());
    let empty_tar = dir.join("empty.tar");
    std::fs::write(&empty_tar, b"not a tar").unwrap();
    assert!(client.volume_restore(&empty_tar.to_string_lossy(), "newvol2", "").await.is_err());
    assert!(client.volume_restore("/tmp/lmdesk-no-backup.tar", "newvol2", "").await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .volume_restore_progress(&backup.to_string_lossy(), "restoredvol2", "", Some(cancel), None)
        .await
        .is_err());
    // helper / cleanup / topology
    let helper = client.create_volume_helper_opts("data", "", true).await.unwrap();
    assert_eq!(helper, "newcontainer1");
    assert!(client.create_volume_helper_opts("data", "bad image", false).await.is_err());
    assert_eq!(client.cleanup_volume_helpers().await.unwrap(), 2);
    let graph = client.topology().await.unwrap();
    assert!(graph.nodes.iter().any(|n| n.kind == "container"));
    // rename 错误映射
    client.rename_container("abc123", "web-2").await.unwrap();
    let err = client.rename_container("abc123", "taken-name").await.unwrap_err();
    assert!(err.to_string().contains("重命名容器失败"), "{err}");
    assert!(client.rename_container("", "web-2").await.is_err());
    assert!(client.rename_container("abc123", "-bad").await.is_err());
    // create_and_start 全重启策略 + 空项跳过
    for policy in ["no", "always", "on-failure", "weird", ""] {
        let created = client
            .create_and_start_container(&CreateContainerParams {
                image: "nginx:latest".into(),
                name: Some("  ".into()),
                ports: vec!["".into(), "8080:80".into()],
                env: vec!["".into(), "A=1".into()],
                volumes: vec!["".into()],
                command: vec![],
                restart_policy: Some(policy.into()),
            })
            .await
            .unwrap();
        assert_eq!(created["id"], json!("newcontainer1"));
    }
    assert!(client
        .create_and_start_container(&CreateContainerParams {
            image: "nginx".into(),
            env: vec!["=bad".into()],
            ..Default::default()
        })
        .await
        .is_err());
    assert!(client
        .create_and_start_container(&CreateContainerParams {
            image: "nginx".into(),
            volumes: vec!["onlyone".into()],
            ..Default::default()
        })
        .await
        .is_err());
    // commit/tag 空 tag
    let committed = client.commit_container("abc123", "repo/web", "", "", "", false).await.unwrap();
    assert_eq!(committed["image"], json!("repo/web:latest"));
    client.tag_image("nginx", "repo/nginx", "").await.unwrap();
    // export/import 错误路径
    assert!(client.export_image_to_file("", "/tmp/x.tar").await.is_err());
    assert!(client.export_image_to_file("nginx", "").await.is_err());
    assert!(client.export_image_to_file("nginx", "relative.tar").await.is_ok());
    let _ = std::fs::remove_file("relative.tar");
    assert!(client.import_image_from_file("").await.is_err());
}

#[tokio::test]
pub(super) async fn cov_mock_progress() {
    let dir = tmp_dir("progress");
    let client = mock_client(MockCfg::default()).await;
    let progress = StdArc::new(StdMutex::new(Vec::new()));
    let p2 = progress.clone();
    let r = client
        .pull_image_progress(
            "nginx:latest",
            None,
            Some(StdArc::new(move |p: TaskProgress| p2.lock().unwrap().push(p.percent))),
        )
        .await
        .unwrap();
    assert_eq!(r["status"], json!("Download complete"));
    assert!(!progress.lock().unwrap().is_empty());
    assert!(client.pull_image_progress("errpull:latest", None, None).await.is_err());
    assert!(client.pull_image_progress("", None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client.pull_image_progress("nginx", Some(cancel), None).await.is_err());
    let r = client.push_image_progress("repo/nginx:v1", None, None, None).await.unwrap();
    assert!(r["status"].as_str().unwrap().contains("digest"));
    assert!(client.push_image_progress("errpush:v1", None, None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client.push_image_progress("repo/nginx", None, Some(cancel), None).await.is_err());
    // export progress
    let dest = dir.join("img.tar");
    let n = client.export_image_progress("nginx", &dest.to_string_lossy(), None, None).await.unwrap();
    assert_eq!(n, 16);
    assert!(dest.is_file());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    let dest2 = dir.join("img2.tar");
    assert!(client
        .export_image_progress("nginx", &dest2.to_string_lossy(), Some(cancel), None)
        .await
        .is_err());
    assert!(!dest2.exists());
    assert!(client.export_image_progress("", "/tmp/x.tar", None, None).await.is_err());
    assert!(client.export_image_progress("nginx", "", None, None).await.is_err());
    assert!(client
        .export_image_progress("nginx", "/nonexistent-dir-xyz/x.tar", None, None)
        .await
        .is_err());
    // import progress
    let r = client.import_image_progress(&dest.to_string_lossy(), None, None).await.unwrap();
    assert!(r["stream"].as_str().unwrap().contains("Loaded"));
    assert!(client.import_image_progress("/tmp/lmdesk-no-import.tar", None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .import_image_progress(&dest.to_string_lossy(), Some(cancel), None)
        .await
        .is_err());
    // logs stream
    let lines = StdArc::new(StdMutex::new(Vec::new()));
    let lines2 = lines.clone();
    let last_ts = client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions::default(),
            None,
            StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line))),
        )
        .await
        .unwrap();
    assert!(last_ts.contains('T'), "{last_ts}");
    assert!(lines.lock().unwrap().iter().any(|(k, _)| k == "stderr"));
    let lines = StdArc::new(StdMutex::new(Vec::new()));
    let lines2 = lines.clone();
    client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions { keyword: "error".into(), tail: "".into(), ..Default::default() },
            None,
            StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line))),
        )
        .await
        .unwrap();
    assert_eq!(lines.lock().unwrap().len(), 1);
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    let last_ts = client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions { follow: true, ..Default::default() },
            Some(cancel),
            StdArc::new(|_, _| {}),
        )
        .await
        .unwrap();
    assert!(last_ts.is_empty());
    assert!(client
        .container_logs_stream("", &LogStreamOptions::default(), None, StdArc::new(|_, _| {}))
        .await
        .is_err());
    // pull 空流
    let client = mock_client(MockCfg { pull_empty: true, ..Default::default() }).await;
    assert_eq!(client.pull_image("nginx").await.unwrap(), serde_json::Value::Null);
    // import 错误流
    let client = mock_client(MockCfg { load_error: true, ..Default::default() }).await;
    assert!(client.import_image_progress(&dest.to_string_lossy(), None, None).await.is_err());
    // stats 空流/超时
    let client = mock_client(MockCfg { stats_mode: 1, ..Default::default() }).await;
    assert!(client.container_stats("abc123").await.is_err());
    let addr = spawn_mock(MockCfg { stats_mode: 2, ..Default::default() });
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 1,
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert!(client.container_stats("abc123").await.is_err());
}
