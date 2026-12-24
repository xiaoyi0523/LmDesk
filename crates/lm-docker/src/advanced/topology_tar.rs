use super::*;

/// 由容器列表 JSON（list_containers 形态）构建关系图：
/// 容器-端口、容器-网络、容器-挂载卷、Compose 服务-容器。
pub fn build_topology(containers: &serde_json::Value) -> TopologyGraph {
    let mut graph = TopologyGraph::default();
    let mut seen: Vec<String> = Vec::new();
    let mut add_node = |graph: &mut TopologyGraph, node: TopologyNode| {
        if !seen.contains(&node.id) {
            seen.push(node.id.clone());
            graph.nodes.push(node);
        }
    };
    let Some(list) = containers.as_array() else { return graph };
    for c in list {
        let cid = c["Id"].as_str().unwrap_or("").chars().take(12).collect::<String>();
        let name = c["Names"][0]
            .as_str()
            .unwrap_or(&cid)
            .trim_start_matches('/')
            .to_string();
        let container_node = format!("container:{cid}");
        add_node(&mut graph, TopologyNode {
            id: container_node.clone(),
            kind: "container".into(),
            label: name.clone(),
            detail: format!(
                "{} · {}",
                c["Image"].as_str().unwrap_or(""),
                c["State"].as_str().unwrap_or("")
            ),
        });
        // Compose 服务
        let labels = &c["Labels"];
        if let (Some(project), Some(service)) = (
            labels["com.docker.compose.project"].as_str(),
            labels["com.docker.compose.service"].as_str(),
        ) {
            let svc_node = format!("compose:{project}/{service}");
            add_node(&mut graph, TopologyNode {
                id: svc_node.clone(),
                kind: "compose_service".into(),
                label: format!("{project}/{service}"),
                detail: "Compose 服务".into(),
            });
            graph.edges.push(TopologyEdge {
                from: svc_node,
                to: container_node.clone(),
                relation: "包含容器".into(),
            });
        }
        if let Some(ports) = c["Ports"].as_array() {
            for p in ports {
                if let (Some(public), Some(private)) = (p["PublicPort"].as_u64(), p["PrivatePort"].as_u64()) {
                    let proto = p["Type"].as_str().unwrap_or("tcp");
                    let port_node = format!("port:{public}/{proto}");
                    add_node(&mut graph, TopologyNode {
                        id: port_node.clone(),
                        kind: "port".into(),
                        label: format!("{public}/{proto}"),
                        detail: format!("映射到容器 {private}/{proto}"),
                    });
                    graph.edges.push(TopologyEdge {
                        from: container_node.clone(),
                        to: port_node,
                        relation: format!("发布端口 -> {private}/{proto}"),
                    });
                }
            }
        }
        if let Some(networks) = c["NetworkSettings"]["Networks"].as_object() {
            for net in networks.keys() {
                let net_node = format!("network:{net}");
                add_node(&mut graph, TopologyNode {
                    id: net_node.clone(),
                    kind: "network".into(),
                    label: net.clone(),
                    detail: "Docker 网络".into(),
                });
                graph.edges.push(TopologyEdge {
                    from: container_node.clone(),
                    to: net_node,
                    relation: "接入网络".into(),
                });
            }
        }
        if let Some(mounts) = c["Mounts"].as_array() {
            for m in mounts {
                let dest = m["Destination"].as_str().unwrap_or("");
                if let Some(vol) = m["Name"].as_str() {
                    let vol_node = format!("volume:{vol}");
                    add_node(&mut graph, TopologyNode {
                        id: vol_node.clone(),
                        kind: "volume".into(),
                        label: vol.to_string(),
                        detail: format!("挂载到 {dest}"),
                    });
                    graph.edges.push(TopologyEdge {
                        from: container_node.clone(),
                        to: vol_node,
                        relation: format!("挂载卷 -> {dest}"),
                    });
                } else if let Some(src) = m["Source"].as_str() {
                    let bind_node = format!("bind:{src}");
                    add_node(&mut graph, TopologyNode {
                        id: bind_node.clone(),
                        kind: "bind".into(),
                        label: src.to_string(),
                        detail: format!("绑定挂载到 {dest}"),
                    });
                    graph.edges.push(TopologyEdge {
                        from: container_node.clone(),
                        to: bind_node,
                        relation: format!("绑定挂载 -> {dest}"),
                    });
                }
            }
        }
    }
    graph
}

/// 点击节点的影响范围：与该节点相连的边与对端节点。
pub fn topology_impact(graph: &TopologyGraph, node_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in &graph.edges {
        if e.from == node_id {
            out.push(format!("{} -> {}", e.relation, e.to));
        } else if e.to == node_id {
            out.push(format!("{} <- {}", e.relation, e.from));
        }
    }
    out
}

// ---------- tar 打包/解包（构建上下文、容器文件、卷备份共用，ustar） ----------

pub fn tar_pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in files {
        let mut header = [0u8; 512];
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len().min(100);
        header[..name_len].copy_from_slice(&name_bytes[..name_len]);
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|b| *b as u32).sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        out.extend(std::iter::repeat_n(0u8, pad));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

/// 解析 tar 为 (路径, 大小, 是否目录) 清单；不解出内容（浏览/核对用）。
pub fn tar_list(data: &[u8]) -> Vec<(String, u64, bool)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset + 512 <= data.len() {
        let header = &data[offset..offset + 512];
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let name = String::from_utf8_lossy(&header[..100])
            .trim_end_matches('\0')
            .to_string();
        let prefix = String::from_utf8_lossy(&header[345..500])
            .trim_end_matches('\0')
            .to_string();
        let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let size_str = String::from_utf8_lossy(&header[124..136]);
        let size = u64::from_str_radix(size_str.trim().trim_end_matches('\0').trim(), 8).unwrap_or(0);
        let is_dir = header[156] == b'5' || full.ends_with('/');
        if !full.is_empty() {
            out.push((full, size, is_dir));
        }
        offset += 512 + ((size as usize + 511) / 512) * 512;
    }
    out
}
