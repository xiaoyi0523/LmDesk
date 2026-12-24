use super::*;

#[test]
fn compose_binding_and_parse() {
    let binding = ComposeBinding {
        asset_id: "a1".into(),
        asset_name: "生产机".into(),
        compose_file: "/opt/app/docker-compose.yml".into(),
        project_name: "app".into(),
        target_label: "远程 Docker".into(),
    };
    assert!(check_compose_binding(&binding, "a1").is_ok());
    assert!(check_compose_binding(&binding, "local").is_err());
    let (project, services) = parse_compose_project(
        "name: myapp\nservices:\n  web:\n    image: nginx\n  db:\n    image: mysql\nvolumes:\n  data:\n",
    );
    assert_eq!(project, "myapp");
    assert_eq!(services, vec!["web", "db"]);
    let params = DockerParams {
        endpoint: DockerEndpoint::UnixSocket { path: "/var/run/docker.sock".into() },
        ..Default::default()
    };
    assert!(docker_target_label(&params).contains("本机"));
}

#[test]
fn snapshot_diff_limits() {
    let inspect = serde_json::json!({
        "Id": "abc123", "Name": "/web", "Image": "sha256:old",
        "Config": {"Image": "nginx:1.24", "Env": ["A=1"], "Cmd": ["nginx"], "Labels": {"com.docker.compose.service": "web"}},
        "HostConfig": {
            "Binds": ["data:/data"],
            "PortBindings": {"80/tcp": [{"HostIp": "", "HostPort": "8080"}]},
            "RestartPolicy": {"Name": "unless-stopped"},
            "Memory": 536870912, "NanoCpus": 1500000000, "CpuShares": 512
        }
    });
    let snap = snapshot_from_inspect(&inspect);
    assert_eq!(snap.name, "web");
    assert_eq!(snap.ports, vec!["8080:80/tcp"]);
    assert_eq!(snap.restart_policy, "unless-stopped");
    let diff = container_update_diff(&snap, "nginx:1.25", "sha256:new");
    assert_eq!(diff.len(), 2);
    let limits = ResourceLimits {
        memory_bytes: 1024 * 1024 * 1024,
        cpus: 1.5,
        cpu_shares: 0,
        restart_policy: "always".into(),
    };
    assert!(limits.validate().is_ok());
    assert_eq!(limits.nano_cpus(), 1_500_000_000);
    assert!(ResourceLimits { memory_bytes: 1024, ..Default::default() }.validate().is_err());
}

#[test]
fn topology_graph_and_impact() {
    let containers = serde_json::json!([{
        "Id": "abc123def456", "Names": ["/app-web-1"], "Image": "nginx", "State": "running",
        "Labels": {"com.docker.compose.project": "app", "com.docker.compose.service": "web"},
        "Ports": [{"PublicPort": 8080, "PrivatePort": 80, "Type": "tcp"}],
        "NetworkSettings": {"Networks": {"app_default": {}}},
        "Mounts": [{"Name": "app_data", "Destination": "/data"}]
    }]);
    let graph = build_topology(&containers);
    assert_eq!(graph.nodes.len(), 5); // 容器+服务+端口+网络+卷
    assert_eq!(graph.edges.len(), 4);
    let impact = topology_impact(&graph, "volume:app_data");
    assert_eq!(impact.len(), 1);
    assert!(impact[0].contains("挂载卷"));
}

#[test]
fn tar_roundtrip_list() {
    let tar = tar_pack(&[
        ("Dockerfile".into(), b"FROM busybox\n".to_vec()),
        ("app/main.txt".into(), vec![b'x'; 2000]),
    ]);
    let list = tar_list(&tar);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].0, "Dockerfile");
    assert_eq!(list[1].1, 2000);
}
