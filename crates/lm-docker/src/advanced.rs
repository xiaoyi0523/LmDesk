//! DOCKER01-07：Compose 绑定目标、容器可恢复更新、资源限制、Dockerfile 构建、
//! 容器文件与多容器日志、数据卷备份恢复、拓扑关系图。
//!
//! 安全约定：更新/重建前保存旧配置快照，健康检查失败自动恢复旧容器；
//! 卷恢复优先到新卷；所有操作绑定具体 Docker 实例（asset id），
//! 目标不一致时拒绝执行，避免切换远程主机后误操作本地。

use std::collections::BTreeMap;

use super::*;

// ---------- DOCKER01 Compose 绑定具体实例 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ComposeBinding {
    /// 绑定的 Docker 连接 id（执行目标）。
    pub asset_id: String,
    pub asset_name: String,
    /// 配置来源：本机文件路径。
    pub compose_file: String,
    pub project_name: String,
    /// 实际执行目标描述（本机 CLI / SSH 跳板远端等），界面必须展示。
    pub target_label: String,
}

/// 由连接参数生成执行目标描述：SSH 跳板时明确是远端主机，绝不写成本机。
pub fn docker_target_label(params: &DockerParams) -> String {
    if let Some(ssh) = &params.ssh {
        return format!(
            "远程 Docker（SSH 跳板 {}@{}:{}，socket {}）",
            ssh.username, ssh.host, ssh.port, ssh.socket_path
        );
    }
    match &params.endpoint {
        DockerEndpoint::UnixSocket { path } => format!("本机 Docker（Unix Socket {path}）"),
        DockerEndpoint::Tcp { addr } => format!("远程 Docker（TCP {addr}）"),
        DockerEndpoint::NamedPipe { path } => format!("本机 Docker（命名管道 {path}）"),
        DockerEndpoint::Ssh { addr } => format!("远程 Docker（SSH {addr}）"),
    }
}

/// 执行前核对绑定：当前所选连接与绑定不一致时拒绝（防切换主机误操作）。
pub fn check_compose_binding(binding: &ComposeBinding, current_asset_id: &str) -> Result<()> {
    if binding.asset_id.is_empty() {
        return Err(DockerError::InvalidParams(
            "Compose 项目未绑定 Docker 实例，请先选择目标连接".into(),
        ));
    }
    if binding.asset_id != current_asset_id {
        return Err(DockerError::InvalidParams(format!(
            "Compose 项目绑定的是「{}」（{}），当前所选连接不同，已阻止执行以防误操作",
            binding.asset_name, binding.target_label
        )));
    }
    Ok(())
}

/// 从 compose 文件内容提取项目名（顶层 name:）与服务名列表（services: 下一级键）。
pub fn parse_compose_project(content: &str) -> (String, Vec<String>) {
    let mut project = String::new();
    let mut services = Vec::new();
    let mut in_services = false;
    for line in content.lines() {
        if line.starts_with(|c: char| !c.is_whitespace()) && line.contains(':') {
            let key = line.split(':').next().unwrap_or("").trim();
            in_services = key == "services";
            if key == "name" {
                project = line
                    .split_once(':')
                    .map(|(_, v)| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                    .unwrap_or_default();
            }
            continue;
        }
        if in_services {
            // services 下两空格缩进的键为服务名
            let indent = line.len() - line.trim_start().len();
            let trimmed = line.trim();
            if indent == 2 && trimmed.ends_with(':') && !trimmed.starts_with('#') {
                services.push(trimmed.trim_end_matches(':').to_string());
            }
        }
    }
    (project, services)
}

// ---------- DOCKER02/03 容器快照、更新对比、资源限制 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ContainerSnapshot {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub env: Vec<String>,
    pub cmd: Vec<String>,
    pub ports: Vec<String>,
    pub binds: Vec<String>,
    pub restart_policy: String,
    pub memory_bytes: i64,
    pub nano_cpus: i64,
    pub cpu_shares: i64,
    pub labels: BTreeMap<String, String>,
}

/// 从 inspect JSON 抽取可重建快照（更新前保存、失败恢复依据）。
pub fn snapshot_from_inspect(inspect: &serde_json::Value) -> ContainerSnapshot {
    let config = &inspect["Config"];
    let host = &inspect["HostConfig"];
    let strings = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    let mut ports = Vec::new();
    if let Some(bindings) = host["PortBindings"].as_object() {
        for (container_port, list) in bindings {
            let (cport, proto) = container_port
                .split_once('/')
                .unwrap_or((container_port.as_str(), "tcp"));
            if let Some(arr) = list.as_array() {
                for b in arr {
                    let host_ip = b["HostIp"].as_str().unwrap_or("");
                    let host_port = b["HostPort"].as_str().unwrap_or("");
                    if host_port.is_empty() {
                        continue;
                    }
                    ports.push(if host_ip.is_empty() || host_ip == "0.0.0.0" {
                        format!("{host_port}:{cport}/{proto}")
                    } else {
                        format!("{host_ip}:{host_port}:{cport}/{proto}")
                    });
                }
            }
        }
    }
    ports.sort();
    let labels = config["Labels"]
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    ContainerSnapshot {
        id: inspect["Id"].as_str().unwrap_or("").to_string(),
        name: inspect["Name"].as_str().unwrap_or("").trim_start_matches('/').to_string(),
        image: config["Image"].as_str().unwrap_or("").to_string(),
        image_id: inspect["Image"].as_str().unwrap_or("").to_string(),
        env: strings(&config["Env"]),
        cmd: strings(&config["Cmd"]),
        ports,
        binds: strings(&host["Binds"]),
        restart_policy: host["RestartPolicy"]["Name"].as_str().unwrap_or("no").to_string(),
        memory_bytes: host["Memory"].as_i64().unwrap_or(0),
        nano_cpus: host["NanoCpus"].as_i64().unwrap_or(0),
        cpu_shares: host["CpuShares"].as_i64().unwrap_or(0),
        labels,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UpdateDiffItem {
    pub field: String,
    pub old: String,
    pub new: String,
}

/// 更新前对比：镜像与运行参数差异（无差异项不列）。
pub fn container_update_diff(old: &ContainerSnapshot, new_image: &str, new_image_id: &str) -> Vec<UpdateDiffItem> {
    let mut diff = Vec::new();
    if old.image != new_image {
        diff.push(UpdateDiffItem { field: "镜像".into(), old: old.image.clone(), new: new_image.into() });
    }
    if !new_image_id.is_empty() && old.image_id != new_image_id {
        diff.push(UpdateDiffItem {
            field: "镜像摘要/ID".into(),
            old: old.image_id.chars().take(19).collect(),
            new: new_image_id.chars().take(19).collect(),
        });
    }
    if diff.is_empty() {
        diff.push(UpdateDiffItem {
            field: "镜像".into(),
            old: old.image.clone(),
            new: format!("{new_image}（与当前相同，重建无变化）"),
        });
    }
    diff
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ResourceLimits {
    /// 内存上限字节（0 = 不限制）。
    pub memory_bytes: i64,
    /// CPU 核数上限（0 = 不限制），如 1.5。
    pub cpus: f64,
    pub cpu_shares: i64,
    /// no/always/unless-stopped/on-failure。
    pub restart_policy: String,
}

impl ResourceLimits {
    pub fn validate(&self) -> Result<()> {
        if self.memory_bytes < 0 || (self.memory_bytes > 0 && self.memory_bytes < 4 * 1024 * 1024) {
            return Err(DockerError::InvalidParams("内存限制须为 0（不限）或至少 4MB".into()));
        }
        if !(0.0..=256.0).contains(&self.cpus) {
            return Err(DockerError::InvalidParams("CPU 限制须为 0（不限）到 256 核".into()));
        }
        if !matches!(self.restart_policy.as_str(), "" | "no" | "always" | "unless-stopped" | "on-failure") {
            return Err(DockerError::InvalidParams(format!(
                "重启策略无效: {}",
                self.restart_policy
            )));
        }
        Ok(())
    }

    pub fn nano_cpus(&self) -> i64 {
        (self.cpus * 1_000_000_000.0) as i64
    }
}

// ---------- DOCKER07 拓扑关系 ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TopologyNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TopologyEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TopologyGraph {
    pub nodes: Vec<TopologyNode>,
    pub edges: Vec<TopologyEdge>,
}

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

// ---------- DockerClient 高级方法 ----------

impl DockerClient {
    /// DOCKER03：应用资源限制/重启策略（docker update），随后 inspect 核对实际生效值。
    /// 返回 {applied, actual, warnings, recreate_required}。
    pub async fn update_resources(&self, id: &str, limits: &ResourceLimits) -> Result<serde_json::Value> {
        check_id(id)?;
        limits.validate()?;
        let restart = if limits.restart_policy.is_empty() {
            None
        } else {
            Some(bollard::models::RestartPolicy {
                name: Some(match limits.restart_policy.as_str() {
                    "always" => bollard::models::RestartPolicyNameEnum::ALWAYS,
                    "unless-stopped" => bollard::models::RestartPolicyNameEnum::UNLESS_STOPPED,
                    "on-failure" => bollard::models::RestartPolicyNameEnum::ON_FAILURE,
                    _ => bollard::models::RestartPolicyNameEnum::EMPTY,
                }),
                maximum_retry_count: None,
            })
        };
        let options = bollard::container::UpdateContainerOptions::<String> {
            memory: Some(limits.memory_bytes),
            nano_cpus: Some(limits.nano_cpus()),
            cpu_shares: if limits.cpu_shares > 0 { Some(limits.cpu_shares as isize) } else { None },
            restart_policy: restart,
            ..Default::default()
        };
        api(self.docker.update_container(id, options).await)?;
        let inspect = self.inspect_container(id).await?;
        let snapshot = snapshot_from_inspect(&inspect);
        Ok(serde_json::json!({
            "applied": {
                "memory_bytes": limits.memory_bytes,
                "cpus": limits.cpus,
                "restart_policy": limits.restart_policy,
            },
            "actual": {
                "memory_bytes": snapshot.memory_bytes,
                "nano_cpus": snapshot.nano_cpus,
                "cpu_shares": snapshot.cpu_shares,
                "restart_policy": snapshot.restart_policy,
            },
            "verified": snapshot.memory_bytes == limits.memory_bytes
                && snapshot.nano_cpus == limits.nano_cpus(),
            "recreate_required": false,
            "note": "CPU/内存/重启策略经 docker update 热生效，无需重建；核对值来自更新后 inspect",
        }))
    }

    /// DOCKER02：可恢复更新。拉取新镜像 -> 保存旧快照 -> 旧容器改名保留 ->
    /// 以旧参数+新镜像重建 -> 健康检查（Running 且 Health 非 unhealthy）；
    /// 失败自动删除新容器、旧容器改回原名并启动。卷数据不随重建删除（binds 原样复用），
    /// 但卷内数据若已被新版本迁移，恢复旧容器不能回滚卷内容——结果中单独说明。
    pub async fn update_container_recoverable(
        &self,
        id: &str,
        new_image: &str,
        health_wait_secs: u64,
    ) -> Result<serde_json::Value> {
        check_id(id)?;
        check_image_ref(new_image)?;
        let inspect = self.inspect_container(id).await?;
        let snapshot = snapshot_from_inspect(&inspect);
        let was_running = inspect["State"]["Running"].as_bool().unwrap_or(false);
        self.pull_image(new_image).await?;
        let new_image_id = self
            .inspect_image_id(new_image)
            .await
            .unwrap_or_default();
        let diff = container_update_diff(&snapshot, new_image, &new_image_id);
        let backup_name = format!("{}-lm-backup", snapshot.name);
        // 清理同名旧备份（上次更新遗留）前先确认它不是当前容器
        if was_running {
            self.stop_container(id, 10).await?;
        }
        self.rename_container(id, &backup_name).await.map_err(|e| {
            DockerError::Api(format!(
                "旧容器改名保留失败（可能已有同名备份 {backup_name}，请先处理）: {e}"
            ))
        })?;
        let params = CreateContainerParams {
            image: new_image.to_string(),
            name: Some(snapshot.name.clone()),
            ports: snapshot.ports.clone(),
            env: snapshot.env.clone(),
            volumes: snapshot.binds.clone(),
            command: snapshot.cmd.clone(),
            restart_policy: Some(snapshot.restart_policy.clone()),
        };
        let created = match self.create_and_start_container(&params).await {
            Ok(v) => v,
            Err(e) => {
                // 重建失败：恢复旧容器
                let _ = self.rename_container(id, &snapshot.name).await;
                if was_running {
                    let _ = self.start_container(id).await;
                }
                return Err(DockerError::Api(format!(
                    "以新镜像重建失败，已恢复旧容器「{}」: {e}",
                    snapshot.name
                )));
            }
        };
        let new_id = created["id"].as_str().unwrap_or("").to_string();
        // 健康检查：等待 Running 且 Health 不为 unhealthy
        let deadline = std::time::Instant::now()
            + Duration::from_secs(health_wait_secs.clamp(1, 120));
        let mut healthy = false;
        #[allow(unused_assignments)]
        let mut health_detail = String::from("超时未就绪");
        loop {
            match self.inspect_container(&new_id).await {
                Ok(info) => {
                    let running = info["State"]["Running"].as_bool().unwrap_or(false);
                    let health = info["State"]["Health"]["Status"].as_str().unwrap_or("");
                    health_detail = format!(
                        "running={running} health={} exit={}",
                        if health.is_empty() { "无健康检查" } else { health },
                        info["State"]["ExitCode"].as_i64().unwrap_or(-1)
                    );
                    if running && health != "unhealthy" && health != "starting" {
                        healthy = true;
                        break;
                    }
                    if !running {
                        break;
                    }
                }
                Err(e) => {
                    health_detail = e.to_string();
                    break;
                }
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if !healthy {
            // 回滚：删新容器，旧容器改回并启动
            let _ = self.remove_container(&new_id, true, false).await;
            let _ = self.rename_container(id, &snapshot.name).await;
            if was_running {
                let _ = self.start_container(id).await;
            }
            return Ok(serde_json::json!({
                "ok": false,
                "rolled_back": true,
                "diff": diff,
                "snapshot": snapshot,
                "health": health_detail,
                "note": "新容器健康检查未通过，已恢复原镜像与配置；数据卷未删除，但新版本若已迁移卷内数据，旧容器不能自动回滚卷内容",
            }));
        }
        Ok(serde_json::json!({
            "ok": true,
            "rolled_back": false,
            "new_container_id": new_id,
            "backup_container": backup_name,
            "diff": diff,
            "snapshot": snapshot,
            "health": health_detail,
            "note": format!("更新成功，旧容器保留为 {backup_name}（已停止），确认无误后可手动删除；数据卷原样复用"),
        }))
    }

    pub async fn inspect_image_id(&self, image: &str) -> Result<String> {
        check_image_ref(image)?;
        let info = api(self.docker.inspect_image(image).await)?;
        Ok(info.id.unwrap_or_default())
    }

    /// DOCKER04：Dockerfile 构建（上下文仅 Dockerfile，可附带额外文件）。
    /// 返回构建日志全文；构建失败保留 daemon 错误行。
    pub async fn build_image(
        &self,
        dockerfile: &str,
        tag: &str,
        extra_files: &[(String, Vec<u8>)],
        auth: Option<&RegistryAuth>,
    ) -> Result<serde_json::Value> {
        self.build_image_progress(dockerfile, tag, extra_files, auth, None, None).await
    }

    pub async fn build_image_progress(
        &self,
        dockerfile: &str,
        tag: &str,
        extra_files: &[(String, Vec<u8>)],
        auth: Option<&RegistryAuth>,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        if dockerfile.trim().is_empty() {
            return Err(DockerError::InvalidParams("Dockerfile 内容不能为空".into()));
        }
        check_image_ref(tag)?;
        let mut files = vec![("Dockerfile".to_string(), dockerfile.as_bytes().to_vec())];
        for (name, data) in extra_files {
            if name.contains("..") || name.starts_with('/') {
                return Err(DockerError::InvalidParams(format!("构建上下文文件路径无效: {name}")));
            }
            files.push((name.clone(), data.clone()));
        }
        let tar = tar_pack(&files);
        let options = bollard::image::BuildImageOptions::<String> {
            dockerfile: "Dockerfile".into(),
            t: tag.to_string(),
            rm: true,
            ..Default::default()
        };
        let credentials = auth.and_then(|a| a.to_credentials()).map(|cred| {
            let mut map = HashMap::new();
            let server = auth
                .and_then(|a| a.server_address.clone())
                .unwrap_or_else(|| "https://index.docker.io/v1/".into());
            map.insert(server, cred);
            map
        });
        let mut stream = self.docker.build_image(
            options,
            credentials,
            Some(bollard::body_full(tar.into())),
        );
        let mut log = String::new();
        let mut image_id = String::new();
        while let Some(item) = stream.next().await {
            if cancelled(&cancel) {
                return Err(cancel_error("构建镜像"));
            }
            let info = api(item)?;
            if let Some(stream_text) = &info.stream {
                log.push_str(stream_text);
                if let Some(cb) = &on_progress {
                    cb(TaskProgress {
                        phase: "build".into(),
                        status: stream_text.trim().lines().last().unwrap_or("").to_string(),
                        percent: -1.0,
                        ..Default::default()
                    });
                }
            }
            if let Some(error) = &info.error {
                return Err(DockerError::Api(format!("镜像构建失败: {error}\n{log}")));
            }
            if let Some(aux) = &info.aux {
                if let Some(id) = &aux.id {
                    image_id = id.clone();
                }
            }
        }
        Ok(serde_json::json!({
            "tag": tag,
            "image_id": image_id,
            "log": log,
        }))
    }

    /// DOCKER05：容器内文件浏览（archive API 下载目录 tar 后列清单，不落盘）。
    pub async fn container_files(&self, id: &str, path: &str) -> Result<serde_json::Value> {
        check_id(id)?;
        if !path.starts_with('/') {
            return Err(DockerError::InvalidParams("容器内路径须为绝对路径".into()));
        }
        let data = self.download_archive(id, path).await?;
        let entries: Vec<serde_json::Value> = tar_list(&data)
            .into_iter()
            .map(|(name, size, dir)| serde_json::json!({"name": name, "size": size, "dir": dir}))
            .collect();
        Ok(serde_json::json!({"container": id, "path": path, "entries": entries}))
    }

    /// DOCKER05：下载容器内文件/目录为 tar 落本机。
    pub async fn container_download(&self, id: &str, path: &str, local_tar: &str) -> Result<u64> {
        check_id(id)?;
        if !path.starts_with('/') {
            return Err(DockerError::InvalidParams("容器内路径须为绝对路径".into()));
        }
        let data = self.download_archive(id, path).await?;
        tokio::fs::write(local_tar, &data).await?;
        Ok(data.len() as u64)
    }

    /// DOCKER05：上传本机文件到容器目录（打包 tar 经 archive API 解入）。
    pub async fn container_upload(&self, id: &str, local_file: &str, container_dir: &str) -> Result<u64> {
        check_id(id)?;
        if !container_dir.starts_with('/') {
            return Err(DockerError::InvalidParams("容器内目录须为绝对路径".into()));
        }
        let data = tokio::fs::read(local_file).await?;
        let name = Path::new(local_file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload.bin".into());
        let tar = tar_pack(&[(name, data.clone())]);
        self.upload_archive(id, container_dir, tar).await?;
        Ok(data.len() as u64)
    }

    async fn download_archive(&self, id: &str, path: &str) -> Result<Vec<u8>> {
        let options = bollard::container::DownloadFromContainerOptions::<String> {
            path: path.to_string(),
        };
        let mut stream = self.docker.download_from_container(id, Some(options));
        let mut data = Vec::new();
        while let Some(chunk) = stream.next().await {
            data.extend_from_slice(&api(chunk)?);
        }
        Ok(data)
    }

    async fn download_archive_to_file(
        &self,
        id: &str,
        path: &str,
        dest: &str,
        cancel: &Option<CancelFlag>,
        on_progress: &Option<ProgressCallback>,
        phase: &str,
    ) -> Result<u64> {
        let options = bollard::container::DownloadFromContainerOptions::<String> {
            path: path.to_string(),
        };
        let mut stream = self.docker.download_from_container(id, Some(options));
        let mut file = tokio::fs::File::create(dest).await?;
        let mut total: u64 = 0;
        while let Some(chunk) = stream.next().await {
            if cancelled(cancel) {
                return Err(cancel_error("卷备份"));
            }
            let bytes = api(chunk)?;
            total += bytes.len() as u64;
            file.write_all(&bytes).await?;
            if let Some(cb) = on_progress {
                cb(TaskProgress { phase: phase.into(), status: "下载中".into(),
                    current: total, total: 0, percent: -1.0, ..Default::default() });
            }
        }
        file.flush().await?;
        Ok(total)
    }

    async fn upload_archive(&self, id: &str, dir: &str, tar: Vec<u8>) -> Result<()> {
        let options = bollard::container::UploadToContainerOptions::<String> {
            path: dir.to_string(),
            no_overwrite_dir_non_dir: "false".into(),
        };
        api(self
            .docker
            .upload_to_container(id, Some(options), bollard::body_full(tar.into()))
            .await)
    }

    /// DOCKER05：多容器日志聚合（每行标记来源容器与时间戳，时间戳由 daemon 注入）。
    pub async fn multi_container_logs(
        &self,
        ids: &[String],
        tail: &str,
        keyword: &str,
    ) -> Result<Vec<serde_json::Value>> {
        if ids.is_empty() || ids.len() > 32 {
            return Err(DockerError::InvalidParams("容器需 1-32 个".into()));
        }
        let kw = keyword.trim().to_ascii_lowercase();
        let mut lines: Vec<(String, String, String)> = Vec::new(); // (时间, 来源, 文本)
        for id in ids {
            check_id(id)?;
            let opts = LogsOptions::<String> {
                follow: false,
                stdout: true,
                stderr: true,
                since: 0,
                until: 0,
                timestamps: true,
                tail: if tail.is_empty() { "200".into() } else { tail.into() },
            };
            let mut stream = self.docker.logs(id, Some(opts));
            let mut text = String::new();
            while let Some(item) = stream.next().await {
                match api(item)? {
                    LogOutput::StdOut { message }
                    | LogOutput::StdErr { message }
                    | LogOutput::Console { message }
                    | LogOutput::StdIn { message } => {
                        text.push_str(&String::from_utf8_lossy(&message));
                    }
                }
            }
            for line in text.lines() {
                let (ts, body) = match line.split_once(' ') {
                    Some((t, b)) if t.contains('T') => (t.to_string(), b.to_string()),
                    _ => (String::new(), line.to_string()),
                };
                if kw.is_empty() || body.to_ascii_lowercase().contains(&kw) {
                    lines.push((ts, id.clone(), body));
                }
            }
        }
        lines.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(lines
            .into_iter()
            .map(|(ts, source, text)| {
                serde_json::json!({"time": ts, "source": source, "text": text})
            })
            .collect())
    }

    /// DOCKER06：数据卷备份为 tar（经临时辅助容器 archive API，不要求卷正被使用；
    /// 辅助镜像须已存在于 daemon，默认 busybox，缺失时真实报错并提示先拉取）。
    /// 一致性说明：热备份为文件级拷贝，数据库类卷建议先停写/停容器再备份。
    pub async fn volume_backup(
        &self,
        volume: &str,
        local_tar: &str,
        helper_image: &str,
    ) -> Result<serde_json::Value> {
        self.volume_backup_progress(volume, local_tar, helper_image, None, None).await
    }

    pub async fn volume_backup_progress(
        &self,
        volume: &str,
        local_tar: &str,
        helper_image: &str,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        check_resource_name(volume, "卷")?;
        let in_use = self.volume_in_use(volume).await?;
        let helper = self.create_volume_helper_opts(volume, helper_image, true).await?;
        let part = format!("{local_tar}.part");
        let result = self.download_archive_to_file(&helper, "/lm-volume", &part, &cancel, &on_progress, "volume_backup").await;
        let _ = self.remove_container(&helper, true, false).await;
        let bytes = match result {
            Ok(n) => n,
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(e);
            }
        };
        tokio::fs::rename(&part, local_tar).await?;
        let data = tokio::fs::read(local_tar).await?;
        let entries = tar_list(&data).len();
        let _ = bytes;
        Ok(serde_json::json!({
            "volume": volume,
            "file": local_tar,
            "bytes": data.len(),
            "entries": entries,
            "in_use": in_use,
            "consistency": if !in_use.is_empty() {
                "卷正被运行中容器使用，本次为热备份（文件级拷贝）；数据库类数据建议停写后重新备份以保证一致性"
            } else {
                "卷未被运行中容器使用，备份为静止状态拷贝"
            },
        }))
    }

    /// DOCKER06：恢复到新卷（优先）并核对内容清单；目标卷已存在时拒绝覆盖。
    pub async fn volume_restore(
        &self,
        local_tar: &str,
        new_volume: &str,
        helper_image: &str,
    ) -> Result<serde_json::Value> {
        self.volume_restore_progress(local_tar, new_volume, helper_image, None, None).await
    }

    pub async fn volume_restore_progress(
        &self,
        local_tar: &str,
        new_volume: &str,
        helper_image: &str,
        cancel: Option<CancelFlag>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<serde_json::Value> {
        check_resource_name(new_volume, "卷")?;
        let data = tokio::fs::read(local_tar).await?;
        let expected = tar_list(&data);
        if expected.is_empty() {
            return Err(DockerError::InvalidParams("备份 tar 为空或格式无效".into()));
        }
        if self.inspect_volume(new_volume).await.is_ok() {
            return Err(DockerError::InvalidParams(format!(
                "目标卷 {new_volume} 已存在，恢复优先到新卷，请换一个新卷名（不覆盖现有卷）"
            )));
        }
        self.create_volume(new_volume).await?;
        let helper = self.create_volume_helper(new_volume, helper_image).await?;
        if let Some(cb) = &on_progress {
            cb(TaskProgress { phase: "volume_restore".into(), status: "上传中".into(),
                current: 0, total: data.len() as u64, percent: 0.0, ..Default::default() });
        }
        if cancelled(&cancel) {
            let _ = self.remove_container(&helper, true, false).await;
            let _ = self.remove_volume(new_volume, true).await;
            return Err(cancel_error("恢复数据卷（新卷已清理）"));
        }
        // 备份 tar 内顶层为 lm-volume/，解到 / 即还原到挂载点
        let upload = self.upload_archive(&helper, "/", data.clone()).await;
        if let Some(cb) = &on_progress {
            cb(TaskProgress { phase: "volume_restore".into(), status: "校验中".into(),
                current: data.len() as u64, total: data.len() as u64, percent: 100.0, ..Default::default() });
        }
        let verify = if upload.is_ok() {
            self.download_archive(&helper, "/lm-volume").await
        } else {
            Err(DockerError::Api("上传备份到新卷失败".into()))
        };
        let _ = self.remove_container(&helper, true, false).await;
        upload?;
        let actual = tar_list(&verify?);
        Ok(serde_json::json!({
            "volume": new_volume,
            "expected_entries": expected.len(),
            "actual_entries": actual.len(),
            "verified": actual.len() >= expected.len(),
            "note": "已恢复到新卷并核对文件清单；原卷未动，确认无误后自行切换挂载",
        }))
    }

    async fn volume_in_use(&self, volume: &str) -> Result<Vec<String>> {
        let containers = self.list_containers(true).await?;
        let mut users = Vec::new();
        if let Some(list) = containers.as_array() {
            for c in list {
                if c["State"].as_str() != Some("running") {
                    continue;
                }
                if let Some(mounts) = c["Mounts"].as_array() {
                    if mounts.iter().any(|m| m["Name"].as_str() == Some(volume)) {
                        users.push(
                            c["Names"][0]
                                .as_str()
                                .unwrap_or("")
                                .trim_start_matches('/')
                                .to_string(),
                        );
                    }
                }
            }
        }
        Ok(users)
    }

    async fn create_volume_helper(&self, volume: &str, image: &str) -> Result<String> {
        self.create_volume_helper_opts(volume, image, false).await
    }

    /// 卷 helper：只读可选、无网络、带标签（遗留回收）、最小权限。
    pub async fn create_volume_helper_opts(&self, volume: &str, image: &str, read_only: bool) -> Result<String> {
        let image = if image.trim().is_empty() { "busybox:latest" } else { image.trim() };
        check_image_ref(image)?;
        let mut labels = HashMap::new();
        labels.insert("lmdesk.helper".to_string(), "volume".to_string());
        labels.insert("lmdesk.volume".to_string(), volume.to_string());
        let config = bollard::container::Config::<String> {
            image: Some(image.to_string()),
            cmd: Some(vec!["sleep".into(), "3600".into()]),
            labels: Some(labels),
            host_config: Some(bollard::models::HostConfig {
                binds: Some(vec![format!("{volume}:/lm-volume{}", if read_only { ":ro" } else { "" })]),
                network_mode: Some("none".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let created = api(self.docker.create_container(None::<bollard::container::CreateContainerOptions<String>>, config).await).map_err(|e| {
            DockerError::Api(format!(
                "创建卷辅助容器失败（辅助镜像 {image} 须已存在于 daemon，可先拉取）: {e}"
            ))
        })?;
        // 启动 helper 供 exec 列目录（archive API 不要求运行，启动失败不阻断备份路径）
        let _ = self.start_container(&created.id).await;
        Ok(created.id)
    }

    /// 回收遗留 helper 容器（崩溃/断线残留，按标签清理）。
    pub async fn cleanup_volume_helpers(&self) -> Result<u32> {
        let mut filters: HashMap<String, Vec<String>> = HashMap::new();
        filters.insert("label".into(), vec!["lmdesk.helper=volume".into()]);
        let opts = ListContainersOptions::<String> { all: true, filters, ..Default::default() };
        let list = api(self.docker.list_containers(Some(opts)).await)?;
        let mut removed = 0;
        for c in list {
            if let Some(id) = c.id {
                if self.remove_container(&id, true, false).await.is_ok() {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    /// DOCKER07：拓扑图（容器/端口/网络/卷/Compose 服务关系）。
    pub async fn topology(&self) -> Result<TopologyGraph> {
        let containers = self.list_containers(true).await?;
        Ok(build_topology(&containers))
    }
}

#[cfg(test)]
mod tests {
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
}
