//! Docker 客户端本地 mock daemon 测试（TCP HTTP）：真跑 bollard 请求，
//! 覆盖 ping/version/容器/镜像/网络/卷与错误状态。SSH 跳板仍需真实远端，
//! 不在此测（见 unreachable 测试）。

use std::sync::{Arc, Mutex};

use lm_docker::{DockerClient, DockerEndpoint, DockerParams};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
}

async fn start_mock_daemon() -> (u16, Arc<Mutex<Vec<Recorded>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded2 = recorded.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let recorded = recorded2.clone();
            tokio::spawn(async move {
                let (read_half, mut write_half) = tokio::io::split(stream);
                let mut reader = BufReader::new(read_half);
                loop {
                    let mut request_line = String::new();
                    match reader.read_line(&mut request_line).await {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {}
                    }
                    if request_line.trim().is_empty() {
                        continue;
                    }
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    let mut content_length = 0usize;
                    let mut chunked = false;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let line = line.trim_end();
                        if line.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            match k.trim().to_ascii_lowercase().as_str() {
                                "content-length" => {
                                    content_length = v.trim().parse().unwrap_or(0)
                                }
                                "transfer-encoding" => {
                                    chunked = v.trim().eq_ignore_ascii_case("chunked")
                                }
                                _ => {}
                            }
                        }
                    }
                    if chunked {
                        loop {
                            let mut size_line = String::new();
                            if reader.read_line(&mut size_line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            let size = usize::from_str_radix(size_line.trim(), 16).unwrap_or(0);
                            if size == 0 {
                                // 尾部 CRLF
                                let mut tail = String::new();
                                let _ = reader.read_line(&mut tail).await;
                                break;
                            }
                            let mut buf = vec![0u8; size + 2];
                            if reader.read_exact(&mut buf).await.is_err() {
                                return;
                            }
                        }
                    } else if content_length > 0 {
                        let mut buf = vec![0u8; content_length];
                        if reader.read_exact(&mut buf).await.is_err() {
                            return;
                        }
                    }
                    recorded.lock().unwrap().push(Recorded {
                        method: method.clone(),
                        path: path.clone(),
                    });
                    let (status, body) = route(&method, &path);
                    let reason = match status {
                        200 => "OK",
                        201 => "Created",
                        204 => "No Content",
                        304 => "Not Modified",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nApi-Version: 1.44\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
                        body.len()
                    );
                    if write_half.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, recorded)
}

fn route(method: &str, path: &str) -> (u16, String) {
    // 去掉 /v1.44 版本前缀与查询串
    let clean = path.split('?').next().unwrap_or(path);
    let clean = match clean.strip_prefix("/v") {
        // 版本前缀形如 /v1.44/...；/volumes 这类路径不能误剥
        Some(rest) if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
            match rest.find('/') {
                Some(i) => &rest[i..],
                None => clean,
            }
        }
        _ => clean,
    };
    match (method, clean) {
        ("GET", "/_ping") => (200, "OK".into()),
        ("GET", "/version") => (
            200,
            json!({"Version": "24.0.7", "ApiVersion": "1.44", "Os": "linux", "Arch": "amd64"})
                .to_string(),
        ),
        ("GET", "/containers/json") => (
            200,
            json!([{
                "Id": "abc123",
                "Names": ["/web"],
                "Image": "nginx:latest",
                "State": "running",
                "Status": "Up 2 hours"
            }])
            .to_string(),
        ),
        ("GET", "/images/json") => (
            200,
            json!([{
                "Id": "sha256:deadbeef",
                "ParentId": "",
                "RepoTags": ["nginx:latest"],
                "RepoDigests": [],
                "Created": 1700000000,
                "Size": 187000000,
                "VirtualSize": 187000000,
                "SharedSize": -1,
                "Containers": -1,
                "Labels": {}
            }])
                .to_string(),
        ),
        ("GET", "/networks") => (
            200,
            json!([{
                "Id": "net1",
                "Name": "bridge",
                "Driver": "bridge",
                "Scope": "local",
                "Created": "2024-01-01T00:00:00Z",
                "Internal": false,
                "Attachable": false,
                "Ingress": false,
                "ConfigOnly": false,
                "Labels": {}
            }]).to_string(),
        ),
        ("GET", "/volumes") => (
            200,
            json!({"Volumes": [{
                "Name": "data",
                "Driver": "local",
                "Mountpoint": "/var/lib/docker/volumes/data/_data",
                "CreatedAt": "2024-01-01T00:00:00Z",
                "Labels": {},
                "Scope": "local",
                "Options": {}
            }], "Warnings": null})
                .to_string(),
        ),
        ("POST", "/networks/create") => {
            (201, json!({"Id": "net-new", "Warning": ""}).to_string())
        }
        ("POST", "/volumes/create") => (
            201,
            json!({
                "Name": "newvol",
                "Driver": "local",
                "Mountpoint": "/var/lib/docker/volumes/newvol/_data",
                "CreatedAt": "2024-01-01T00:00:00Z",
                "Labels": {},
                "Scope": "local",
                "Options": {}
            })
                .to_string(),
        ),
        ("POST", "/images/create") => (
            200,
            "{\"status\":\"Pulling from library/nginx\"}\n{\"status\":\"Download complete\"}\n"
                .into(),
        ),
        _ => {
            if clean.starts_with("/containers/") && clean.ends_with("/start") {
                (204, String::new())
            } else if clean.starts_with("/containers/") && clean.ends_with("/stop") {
                (204, String::new())
            } else if clean.starts_with("/containers/") && clean.ends_with("/restart") {
                (204, String::new())
            } else if clean.starts_with("/containers/") && clean.ends_with("/rename") {
                if path.contains("name=taken") {
                    (409, json!({"message": "Conflict. The container name \"/taken\" is already in use"}).to_string())
                } else {
                    (204, String::new())
                }
            } else if method == "DELETE" && clean.starts_with("/containers/") {
                (204, String::new())
            } else if method == "DELETE" && clean.starts_with("/images/") {
                (200, json!([{"Untagged": "nginx:latest"}]).to_string())
            } else if method == "DELETE" && clean.starts_with("/networks/") {
                (204, String::new())
            } else if method == "DELETE" && clean.starts_with("/volumes/") {
                (204, String::new())
            } else if clean.starts_with("/containers/") && clean.ends_with("/json") {
                if clean.contains("missing") {
                    (404, json!({"message": "No such container: missing"}).to_string())
                } else {
                    (
                        200,
                        json!({"Id": "abc123", "Name": "/web", "State": {"Running": true}})
                            .to_string(),
                    )
                }
            } else {
                (404, json!({"message": format!("mock 未实现 {method} {clean}")}).to_string())
            }
        }
    }
}

fn tcp_params(port: u16) -> DockerParams {
    DockerParams {
        endpoint: DockerEndpoint::Tcp {
            addr: format!("127.0.0.1:{port}"),
        },
        timeout_secs: 5,
        ssh: None,
        tls: None,
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_daemon_full_paths() {
    let (port, recorded) = start_mock_daemon().await;
    let client = DockerClient::connect(&tcp_params(port)).await.unwrap();

    assert_eq!(client.ping().await.unwrap(), "OK");
    let version = client.version().await.unwrap();
    assert_eq!(version["Version"], json!("24.0.7"));

    let containers = client.list_containers(true).await.unwrap();
    assert_eq!(containers[0]["Names"][0], json!("/web"));
    client.start_container("abc123").await.unwrap();
    client.stop_container("abc123", 10).await.unwrap();
    client.restart_container("abc123", 10).await.unwrap();
    let inspected = client.inspect_container("abc123").await.unwrap();
    assert_eq!(inspected["Name"], json!("/web"));
    // 不存在的容器 -> API 错误
    assert!(client.inspect_container("missing").await.is_err());
    // 重命名：请求打到 /containers/{id}/rename?name=新名
    client.rename_container("abc123", "web-renamed").await.unwrap();
    // 重名冲突 -> 错误（含中文前缀）
    let err = client.rename_container("abc123", "taken").await.unwrap_err();
    assert!(err.to_string().contains("重命名容器失败"), "{err}");
    // 非法新名在发请求前拒绝
    assert!(client.rename_container("abc123", "bad name!").await.is_err());
    assert!(client.rename_container("abc123", "x").await.is_err());
    client.remove_container("abc123", false, false).await.unwrap();
    // 非法 id 在发请求前拒绝
    assert!(client.start_container("  ").await.is_err());

    let images = client.list_images(true).await.unwrap();
    assert_eq!(images[0]["RepoTags"][0], json!("nginx:latest"));
    let pulled = client.pull_image("nginx:latest").await.unwrap();
    assert_eq!(pulled["status"], json!("Download complete"));
    assert!(client.pull_image("  ").await.is_err());
    let removed = client.remove_image("nginx:latest", false).await.unwrap();
    assert_eq!(removed[0]["Untagged"], json!("nginx:latest"));

    let networks = client.list_networks().await.unwrap();
    assert_eq!(networks[0]["Name"], json!("bridge"));
    let created = client.create_network("mynet").await.unwrap();
    assert_eq!(created["Id"], json!("net-new"));
    client.remove_network("net-new").await.unwrap();
    assert!(client.create_network("bad name!").await.is_err());

    let volumes = client.list_volumes().await.unwrap();
    assert_eq!(volumes["Volumes"][0]["Name"], json!("data"));
    let created = client.create_volume("newvol").await.unwrap();
    assert_eq!(created["Name"], json!("newvol"));
    client.remove_volume("newvol", false).await.unwrap();

    // 请求确实打到了 mock（版本前缀路径）
    let reqs = recorded.lock().unwrap().clone();
    assert!(reqs.len() >= 15, "{reqs:?}");
    assert!(reqs.iter().any(|r| r.path.contains("/containers/json")), "{reqs:?}");
    assert!(reqs.iter().any(|r| r.method == "DELETE"), "{reqs:?}");
    assert!(
        reqs.iter().any(|r| r.method == "POST"
            && r.path.contains("/containers/abc123/rename")
            && r.path.contains("name=web-renamed")),
        "{reqs:?}"
    );
}
