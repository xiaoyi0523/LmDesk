use super::*;

pub struct DockerClient {
    pub(crate) docker: Docker,
    pub(crate) timeout_secs: u64,
    /// SSH 跳板隧道（直连时为 None）；必须与 client 同存活，
    /// 否则本地转发端口关闭、后续 API 调用全部失败。
    pub(crate) _tunnel: Option<SshTunnel>,
}

impl DockerClient {
    /// 建立客户端并 ping 验证 daemon 可达；无 daemon / socket 不存在 /
    /// SSH 不可达或认证失败时真实 Err。带 SSH 跳板时先建隧道再 ping，
    /// ping 失败隧道随 Err 一并释放。
    pub async fn connect(params: &DockerParams) -> Result<Self> {
        params.validate()?;
        let (docker, tunnel) = if let Some(ssh) = params.effective_ssh()? {
            ssh.validate()?;
            let conn = Arc::new(
                lm_ssh::SshConnection::connect(&ssh.to_ssh_params(params.timeout_secs)).await?,
            );
            let (addr, forward) = match (&ssh.remote_host, ssh.remote_port) {
                (Some(host), Some(port)) => {
                    conn.clone().local_forward("127.0.0.1:0", host, port).await?
                }
                _ => {
                    conn.clone()
                        .local_forward_unix("127.0.0.1:0", &ssh.socket_path)
                        .await?
                }
            };
            let docker = Docker::connect_with_http(
                &format!("tcp://{addr}"),
                params.timeout_secs,
                API_DEFAULT_VERSION,
            )
            .map_err(|e| DockerError::Connect(e.to_string()))?;
            (docker, Some(SshTunnel { _conn: conn, forward }))
        } else {
            let docker = match &params.endpoint {
                DockerEndpoint::UnixSocket { path } => {
                    #[cfg(unix)]
                    {
                        Docker::connect_with_unix(path, params.timeout_secs, API_DEFAULT_VERSION)
                            .map_err(|e| DockerError::Connect(e.to_string()))?
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = path;
                        return Err(DockerError::Unsupported(
                            "Unix Socket 仅 Unix 平台可用（Windows 请用命名管道或 TCP）".into(),
                        ));
                    }
                }
                DockerEndpoint::Tcp { addr } => {
                    if let Some(tls) = &params.tls {
                        // 2376 双向 TLS：证书三件套真下发 bollard rustls
                        let ca = tls.ca_cert.as_deref().unwrap_or_default();
                        Docker::connect_with_ssl(
                            addr,
                            Path::new(tls.client_key.as_deref().unwrap_or_default()),
                            Path::new(tls.client_cert.as_deref().unwrap_or_default()),
                            Path::new(ca),
                            params.timeout_secs,
                            API_DEFAULT_VERSION,
                        )
                        .map_err(|e| {
                            DockerError::Connect(format!(
                                "Docker TLS 连接构建失败（检查 CA/客户端证书/私钥）: {e}"
                            ))
                        })?
                    } else {
                        let addr = if addr.starts_with("tcp://") || addr.starts_with("http://") {
                            addr.clone()
                        } else {
                            format!("tcp://{addr}")
                        };
                        Docker::connect_with_http(
                            &addr,
                            params.timeout_secs,
                            API_DEFAULT_VERSION,
                        )
                        .map_err(|e| DockerError::Connect(e.to_string()))?
                    }
                }
                DockerEndpoint::NamedPipe { path } => {
                    #[cfg(windows)]
                    {
                        Docker::connect_with_named_pipe(
                            path,
                            params.timeout_secs,
                            API_DEFAULT_VERSION,
                        )
                        .map_err(|e| DockerError::Connect(e.to_string()))?
                    }
                    #[cfg(not(windows))]
                    {
                        return Err(DockerError::Unsupported(format!(
                            "Windows 命名管道仅 Windows 平台可用（当前平台请用 Unix Socket/TCP）: {path}"
                        )));
                    }
                }
                // effective_ssh 已处理 Ssh endpoint，此处不可达；保留真实报错不假装。
                DockerEndpoint::Ssh { addr } => {
                    return Err(DockerError::Unsupported(format!(
                        "SSH endpoint 未能解析为跳板配置: {addr}"
                    )));
                }
            };
            (docker, None)
        };
        let client = Self { docker, timeout_secs: params.timeout_secs, _tunnel: tunnel };
        client.ping().await.map_err(|e| match e {
            // 隧道建好但 ping 不通：多半是远端 socket 不存在/无权限或 sshd 禁止转发，
            // 把上下文带上，方便排查（原始错误保留）。
            DockerError::Api(msg) if client._tunnel.is_some() => DockerError::Connect(format!(
                "SSH 隧道已建立但 Docker daemon 无响应（检查远端 socket 路径/权限与 sshd AllowStreamLocalForwarding）: {msg}"
            )),
            other => other,
        })?;
        Ok(client)
    }

    pub async fn ping(&self) -> Result<String> {
        api(self.docker.ping().await)
    }

    pub async fn version(&self) -> Result<serde_json::Value> {
        to_json(api(self.docker.version().await)?)
    }

    // ---- 容器 ----
    pub async fn list_containers(&self, all: bool) -> Result<serde_json::Value> {
        let opts = ListContainersOptions::<String> {
            all,
            limit: None,
            size: false,
            filters: HashMap::new(),
        };
        to_json(api(self.docker.list_containers(Some(opts)).await)?)
    }

    pub async fn start_container(&self, id: &str) -> Result<()> {
        check_id(id)?;
        api(self
            .docker
            .start_container(id, None::<bollard::container::StartContainerOptions<String>>)
            .await)
    }

    pub async fn stop_container(&self, id: &str, timeout_secs: i64) -> Result<()> {
        check_id(id)?;
        api(self
            .docker
            .stop_container(id, Some(StopContainerOptions { t: timeout_secs }))
            .await)
    }

    pub async fn restart_container(&self, id: &str, timeout_secs: isize) -> Result<()> {
        check_id(id)?;
        api(self
            .docker
            .restart_container(id, Some(RestartContainerOptions { t: timeout_secs }))
            .await)
    }

    pub async fn remove_container(&self, id: &str, force: bool, remove_volumes: bool) -> Result<()> {
        check_id(id)?;
        api(self
            .docker
            .remove_container(
                id,
                Some(RemoveContainerOptions {
                    v: remove_volumes,
                    force,
                    link: false,
                }),
            )
            .await)
    }

    /// 重命名容器（POST /containers/{id}/rename?name=）。新名先按 daemon 规则校验，
    /// 重名/不存在等 daemon 错误原样以中文前缀返回。
    pub async fn rename_container(&self, id: &str, new_name: &str) -> Result<()> {
        check_id(id)?;
        check_resource_name(new_name.trim(), "容器")?;
        api(self
            .docker
            .rename_container(
                id,
                RenameContainerOptions {
                    name: new_name.trim(),
                },
            )
            .await)
        .map_err(|e| match e {
            DockerError::Api(msg) => DockerError::Api(format!("重命名容器失败: {msg}")),
            other => other,
        })
    }

    pub async fn inspect_container(&self, id: &str) -> Result<serde_json::Value> {
        check_id(id)?;
        to_json(api(
            self.docker
                .inspect_container(id, None::<bollard::container::InspectContainerOptions>)
                .await,
        )?)
    }

    /// 取容器日志（非 follow，tail 行；tail="all" 取全部），stdout/stderr 合并为文本。
    pub async fn container_logs(&self, id: &str, tail: &str) -> Result<String> {
        check_id(id)?;
        let opts = LogsOptions::<String> {
            follow: false,
            stdout: true,
            stderr: true,
            since: 0,
            until: 0,
            timestamps: false,
            tail: if tail.is_empty() { "200".into() } else { tail.into() },
        };
        let mut stream = self.docker.logs(id, Some(opts));
        let mut out = String::new();
        while let Some(item) = stream.next().await {
            match api(item)? {
                LogOutput::StdOut { message }
                | LogOutput::StdErr { message }
                | LogOutput::Console { message }
                | LogOutput::StdIn { message } => {
                    out.push_str(&String::from_utf8_lossy(&message));
                }
            }
        }
        Ok(out)
    }

    /// 取一帧容器资源统计（CPU/内存/网络/块 IO 等，原始 JSON）。
    /// `stream=false, one_shot=false`：daemon 内部采两周期后返回一帧，
    /// 故 `precpu_stats` 有值、上层可算 CPU 百分比（约需 1 秒）。
    /// 超过连接参数 `timeout_secs` 未返回首帧则 Err，不无限等待。
    pub async fn container_stats(&self, id: &str) -> Result<serde_json::Value> {
        check_id(id)?;
        let opts = StatsOptions { stream: false, one_shot: false };
        let mut stream = self.docker.stats(id, Some(opts));
        let frame = tokio::time::timeout(
            Duration::from_secs(self.timeout_secs),
            stream.next(),
        )
        .await
        .map_err(|_| {
            DockerError::Api(format!(
                "获取容器 {id} stats 超时（{} 秒无首帧）",
                self.timeout_secs
            ))
        })?;
        match frame {
            Some(item) => to_json(api(item)?),
            None => Err(DockerError::Api(format!(
                "容器 {id} stats 流已结束且无数据帧"
            ))),
        }
    }

    // ---- 镜像 ----
    pub async fn list_images(&self, all: bool) -> Result<serde_json::Value> {
        let opts = ListImagesOptions::<String> {
            all,
            filters: HashMap::new(),
            digests: false,
        };
        to_json(api(self.docker.list_images(Some(opts)).await)?)
    }

    /// 拉取镜像，消费进度流直到完成；返回最后一条进度 JSON。
    pub async fn pull_image(&self, image: &str) -> Result<serde_json::Value> {
        if image.trim().is_empty() || image.contains(char::is_whitespace) {
            return Err(DockerError::InvalidParams("image 无效".into()));
        }
        let opts = CreateImageOptions::<String> {
            from_image: image.into(),
            from_src: String::new(),
            repo: String::new(),
            tag: String::new(),
            platform: String::new(),
            changes: Vec::new(),
        };
        let mut stream = self.docker.create_image(Some(opts), None, None);
        let mut last = serde_json::Value::Null;
        while let Some(item) = stream.next().await {
            last = to_json(api(item)?)?;
        }
        Ok(last)
    }

    pub async fn remove_image(&self, image: &str, force: bool) -> Result<serde_json::Value> {
        check_id(image)?;
        let opts = RemoveImageOptions {
            force,
            noprune: false,
        };
        to_json(api(self.docker.remove_image(image, Some(opts), None).await)?)
    }

    // ---- 网络 / 卷 ----
    pub async fn list_networks(&self) -> Result<serde_json::Value> {
        let opts = bollard::network::ListNetworksOptions::<String> {
            filters: HashMap::new(),
        };
        to_json(api(self.docker.list_networks(Some(opts)).await)?)
    }

    pub async fn list_volumes(&self) -> Result<serde_json::Value> {
        let opts = bollard::volume::ListVolumesOptions::<String> {
            filters: HashMap::new(),
        };
        to_json(api(self.docker.list_volumes(Some(opts)).await)?)
    }

    /// 创建网络（默认 bridge 驱动），返回 daemon 回复 JSON（含 `Id`/`Warning`）。
    pub async fn create_network(&self, name: &str) -> Result<serde_json::Value> {
        check_resource_name(name, "网络")?;
        let req = bollard::models::NetworkCreateRequest {
            name: name.to_string(),
            ..Default::default()
        };
        to_json(api(self.docker.create_network(req).await)?)
    }

    /// 删除网络（传网络 id 或名称均可，daemon 决定）。
    pub async fn remove_network(&self, id: &str) -> Result<()> {
        check_resource_name(id, "网络")?;
        api(self.docker.remove_network(id).await)
    }

    /// 创建命名卷（默认 local 驱动；同名已存在时 daemon 返回已有卷），返回卷 JSON。
    pub async fn create_volume(&self, name: &str) -> Result<serde_json::Value> {
        check_resource_name(name, "卷")?;
        let req = bollard::models::VolumeCreateOptions {
            name: Some(name.to_string()),
            ..Default::default()
        };
        to_json(api(self.docker.create_volume(req).await)?)
    }

    /// 删除命名卷；`force=true` 时即使被容器引用也强制删（daemon 语义）。
    pub async fn remove_volume(&self, name: &str, force: bool) -> Result<()> {
        check_resource_name(name, "卷")?;
        let opts = bollard::volume::RemoveVolumeOptions { force };
        api(self.docker.remove_volume(name, Some(opts)).await)
    }


    pub async fn pause_container(&self, id: &str) -> Result<()> {
        check_id(id)?;
        api(self.docker.pause_container(id).await)
    }

    pub async fn unpause_container(&self, id: &str) -> Result<()> {
        check_id(id)?;
        api(self.docker.unpause_container(id).await)
    }

    /// 保存容器为镜像（docker commit）。
    pub async fn commit_container(
        &self,
        container: &str,
        repo: &str,
        tag: &str,
        comment: &str,
        author: &str,
        pause: bool,
    ) -> Result<serde_json::Value> {
        check_id(container)?;
        check_image_ref(repo)?;
        let opts = CommitContainerOptions::<String> {
            container: container.to_string(),
            repo: repo.to_string(),
            tag: if tag.trim().is_empty() { "latest".into() } else { tag.to_string() },
            comment: comment.to_string(),
            author: author.to_string(),
            pause,
            changes: None,
        };
        let config = bollard::container::Config::<String> { ..Default::default() };
        let committed = api(self.docker.commit_container(opts, config).await)?;
        // bollard stubs 把字段写作 ID，daemon 实际返回 Id 时 id 可能为空；
        // 归一化为 {Id, image}，前端以 repo:tag 为准展示。
        Ok(serde_json::json!({
            "Id": committed.id,
            "image": format!("{}:{}", repo, if tag.trim().is_empty() { "latest" } else { tag }),
        }))
    }

    /// 给镜像添加标签（docker tag）。
    pub async fn tag_image(&self, image: &str, repo: &str, tag: &str) -> Result<()> {
        check_image_ref(image)?;
        check_image_ref(repo)?;
        let opts = TagImageOptions::<String> {
            repo: repo.to_string(),
            tag: if tag.trim().is_empty() { "latest".into() } else { tag.to_string() },
        };
        api(self.docker.tag_image(image, Some(opts)).await)
    }

    /// 推送镜像到仓库（docker push），消费进度流；auth 为空走 daemon 默认凭证。
    pub async fn push_image(
        &self,
        image: &str,
        auth: Option<&RegistryAuth>,
    ) -> Result<serde_json::Value> {
        check_image_ref(image)?;
        let (repo, tag) = split_image_ref(image);
        let opts = PushImageOptions::<String> { tag };
        let cred = auth.and_then(|a| a.to_credentials());
        let mut stream = self.docker.push_image(&repo, Some(opts), cred);
        let mut last = serde_json::Value::Null;
        while let Some(item) = stream.next().await {
            last = to_json(api(item)?)?;
        }
        Ok(last)
    }

    /// 导出镜像为 tar 文件（docker save），流式写盘，返回字节数。
    pub async fn export_image_to_file(&self, image: &str, path: &str) -> Result<u64> {
        check_image_ref(image)?;
        if path.trim().is_empty() {
            return Err(DockerError::InvalidParams("导出路径不能为空".into()));
        }
        let dest = Path::new(path);
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() && !parent.is_dir() {
                return Err(DockerError::InvalidParams(format!(
                    "导出目录不存在: {}",
                    parent.display()
                )));
            }
        }
        let mut file = tokio::fs::File::create(dest).await?;
        let mut stream = self.docker.export_image(image);
        let mut total: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let bytes = api(chunk)?;
            total += bytes.len() as u64;
            file.write_all(&bytes).await?;
        }
        file.flush().await?;
        Ok(total)
    }

    /// 从 tar 文件导入镜像（docker load），流式读文件上传，返回最后一条进度。
    pub async fn import_image_from_file(&self, path: &str) -> Result<serde_json::Value> {
        if path.trim().is_empty() || !Path::new(path).is_file() {
            return Err(DockerError::InvalidParams(format!("导入文件不存在: {path}")));
        }
        // 流式上传：ReaderStream 64KiB 分块读文件，
        // 大镜像 tar 不整文件进内存。读错误截断流（daemon 收到
        // 不完整 tar 会报错，不会静默成功）。
        let file = tokio::fs::File::open(path).await?;
        let reader = tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024);
        let body = futures_util::stream::unfold(reader, |mut reader| async move {
            match reader.next().await {
                Some(Ok(chunk)) => Some((chunk, reader)),
                _ => None,
            }
        });
        let mut stream = self.docker.import_image_stream(
            ImportImageOptions { quiet: false },
            body,
            None,
        );
        let mut last = serde_json::Value::Null;
        while let Some(item) = stream.next().await {
            let info = api(item)?;
            last = serde_json::json!({
                "stream": info.stream, "status": info.status, "id": info.id,
            });
        }
        Ok(last)
    }

    /// 清除未使用镜像（docker image prune）；all_unused=true 连带删未被容器引用的带标签镜像。
    pub async fn prune_images(&self, all_unused: bool) -> Result<serde_json::Value> {
        let mut filters: HashMap<String, Vec<String>> = HashMap::new();
        filters.insert(
            "dangling".into(),
            vec![if all_unused { "false" } else { "true" }.into()],
        );
        let opts = PruneImagesOptions::<String> { filters };
        to_json(api(self.docker.prune_images(Some(opts)).await)?)
    }

    /// 清除未使用数据卷（docker volume prune）；all=true 含命名卷，否则仅匿名卷。
    pub async fn prune_volumes(&self, all: bool) -> Result<serde_json::Value> {
        let mut filters: HashMap<String, Vec<String>> = HashMap::new();
        if all {
            filters.insert("all".into(), vec!["true".into()]);
        }
        let opts = bollard::volume::PruneVolumesOptions::<String> { filters };
        to_json(api(self.docker.prune_volumes(Some(opts)).await)?)
    }

    /// 以镜像创建并启动容器（create + start），返回 {id, warnings}。
    pub async fn create_and_start_container(
        &self,
        params: &CreateContainerParams,
    ) -> Result<serde_json::Value> {
        check_image_ref(&params.image)?;
        let mut exposed: HashMap<String, HashMap<(), ()>> = HashMap::new();
        let mut bindings: HashMap<String, Option<Vec<bollard::models::PortBinding>>> =
            HashMap::new();
        for spec in &params.ports {
            if spec.trim().is_empty() {
                continue;
            }
            let (key, binding) = parse_port_mapping(spec)?;
            exposed.insert(key.clone(), HashMap::new());
            bindings.entry(key).or_default().get_or_insert_with(Vec::new).push(binding);
        }
        let env: Vec<String> = params
            .env
            .iter()
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty())
            .collect();
        for e in &env {
            if !e.contains('=') || e.starts_with('=') {
                return Err(DockerError::InvalidParams(format!(
                    "环境变量无效: {e}（应为 KEY=value）"
                )));
            }
        }
        let binds: Vec<String> = params
            .volumes
            .iter()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();
        for v in &binds {
            let parts: Vec<&str> = v.split(':').collect();
            if parts.len() < 2 || !parts[1].starts_with('/') {
                return Err(DockerError::InvalidParams(format!(
                    "卷挂载无效: {v}（应为 卷名或宿主路径:容器绝对路径[:ro]）"
                )));
            }
        }
        let restart = params
            .restart_policy
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty() && *v != "no")
            .map(|name| bollard::models::RestartPolicy {
                name: Some(match name {
                    "always" => bollard::models::RestartPolicyNameEnum::ALWAYS,
                    "unless-stopped" => {
                        bollard::models::RestartPolicyNameEnum::UNLESS_STOPPED
                    }
                    "on-failure" => bollard::models::RestartPolicyNameEnum::ON_FAILURE,
                    _ => bollard::models::RestartPolicyNameEnum::EMPTY,
                }),
                maximum_retry_count: None,
            });
        let config = bollard::container::Config::<String> {
            image: Some(params.image.clone()),
            env: if env.is_empty() { None } else { Some(env) },
            cmd: if params.command.is_empty() {
                None
            } else {
                Some(params.command.clone())
            },
            exposed_ports: if exposed.is_empty() { None } else { Some(exposed) },
            host_config: Some(bollard::models::HostConfig {
                port_bindings: if bindings.is_empty() { None } else { Some(bindings) },
                binds: if binds.is_empty() { None } else { Some(binds) },
                restart_policy: restart,
                ..Default::default()
            }),
            ..Default::default()
        };
        let opts = params
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|name| bollard::container::CreateContainerOptions::<String> {
                name: name.to_string(),
                platform: None,
            });
        let created = api(self.docker.create_container(opts, config).await)?;
        let id = created.id.clone();
        self.start_container(&id).await?;
        Ok(serde_json::json!({ "id": id, "warnings": created.warnings }))
    }

    pub async fn inspect_volume(&self, name: &str) -> Result<serde_json::Value> {
        check_resource_name(name, "卷")?;
        to_json(api(self.docker.inspect_volume(name).await)?)
    }

    /// 浏览数据卷文件：优先读本机挂载点（daemon 与本机同机时），
    /// 否则找挂载该卷的运行中容器 exec `ls -la`；两者皆不可用真实报错。
    /// `sub_path` 为卷内相对路径（空为根）。
    pub async fn browse_volume(
        &self,
        name: &str,
        sub_path: &str,
    ) -> Result<serde_json::Value> {
        check_resource_name(name, "卷")?;
        let rel = sub_path.trim().trim_start_matches('/');
        if rel.split('/').any(|p| p == "..") {
            return Err(DockerError::InvalidParams("卷内路径不能包含 ..".into()));
        }
        let info = self.inspect_volume(name).await?;
        let mountpoint = info["Mountpoint"].as_str().unwrap_or("").to_string();
        let local_dir = Path::new(&mountpoint).join(rel);
        if !mountpoint.is_empty() && local_dir.is_dir() {
            let mut entries = Vec::new();
            let mut rd = tokio::fs::read_dir(&local_dir).await?;
            while let Some(entry) = rd.next_entry().await? {
                let meta = entry.metadata().await.ok();
                entries.push(serde_json::json!({
                    "name": entry.file_name().to_string_lossy(),
                    "dir": meta.as_ref().is_some_and(|m| m.is_dir()),
                    "size": meta.as_ref().map(|m| m.len()),
                }));
            }
            entries.sort_by(|a, b| {
                b["dir"].as_bool().cmp(&a["dir"].as_bool()).then(
                    a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")),
                )
            });
            return Ok(serde_json::json!({
                "volume": name, "mountpoint": mountpoint, "path": rel,
                "via": "mountpoint", "entries": entries,
            }));
        }
        // 远程 daemon：找挂载该卷的容器 exec ls
        let containers = self.list_containers(true).await?;
        let mut target: Option<(String, String)> = None;
        if let Some(list) = containers.as_array() {
            for c in list {
                let running = c["State"].as_str() == Some("running");
                if !running {
                    continue;
                }
                if let Some(mounts) = c["Mounts"].as_array() {
                    for m in mounts {
                        if m["Name"].as_str() == Some(name) {
                            if let (Some(id), Some(dest)) =
                                (c["Id"].as_str(), m["Destination"].as_str())
                            {
                                target = Some((id.to_string(), dest.to_string()));
                            }
                        }
                    }
                }
                if target.is_some() {
                    break;
                }
            }
        }
        let Some((cid, dest)) = target else {
            return Err(DockerError::Api(format!(
                "无法浏览卷 {name}：本机挂载点 {mountpoint} 不可读，且没有运行中容器挂载该卷可供 exec 查看"
            )));
        };
        let dir = if rel.is_empty() {
            dest.clone()
        } else {
            format!("{}/{}", dest.trim_end_matches('/'), rel)
        };
        let out = self
            .exec(&cid, vec!["ls".into(), "-la".into(), dir.clone()])
            .await?;
        let mut entries = Vec::new();
        for line in out.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 9 {
                continue;
            }
            let fname = parts[8..].join(" ");
            if fname == "." || fname == ".." {
                continue;
            }
            entries.push(serde_json::json!({
                "name": fname,
                "dir": parts[0].starts_with('d'),
                "size": parts[4].parse::<u64>().ok(),
            }));
        }
        Ok(serde_json::json!({
            "volume": name, "mountpoint": mountpoint, "path": rel,
            "via": format!("exec:{cid}"), "entries": entries,
        }))
    }

    // ---- Exec ----
    /// 在容器内创建并运行 exec，收集输出文本。
    pub async fn exec(&self, container: &str, cmd: Vec<String>) -> Result<String> {
        check_id(container)?;
        if cmd.is_empty() {
            return Err(DockerError::InvalidParams("cmd 不能为空".into()));
        }
        let created = api(self
            .docker
            .create_exec(
                container,
                CreateExecOptions::<String> {
                    attach_stdin: Some(false),
                    attach_stdout: Some(true),
                    attach_stderr: Some(true),
                    tty: Some(false),
                    detach_keys: None,
                    env: None,
                    cmd: Some(cmd),
                    privileged: None,
                    user: None,
                    working_dir: None,
                },
            )
            .await)?;
        match api(self
            .docker
            .start_exec(
                &created.id,
                Some(StartExecOptions {
                    detach: false,
                    tty: false,
                    output_capacity: None,
                }),
            )
            .await)?
        {
            StartExecResults::Attached { mut output, .. } => {
                let mut out = String::new();
                while let Some(item) = output.next().await {
                    out.push_str(&api(item)?.to_string());
                }
                Ok(out)
            }
            StartExecResults::Detached => Ok(String::new()),
        }
    }

    /// 打开交互式 exec 会话（attach stdin/stdout/stderr）。
    /// `tty=true` 时分配伪终端（stdout/stderr 合并、可 resize，适合 shell）；
    /// `tty=false` 时输出仍合并读出。会话用法见 [`ExecSession`]。
    pub async fn exec_session(
        &self,
        container: &str,
        cmd: Vec<String>,
        tty: bool,
    ) -> Result<ExecSession> {
        self.exec_session_opts(container, cmd, tty, None, false).await
    }

    /// 同 [`Self::exec_session`]，可指定 exec 用户（用户名或 UID）与特权模式。
    pub async fn exec_session_opts(
        &self,
        container: &str,
        cmd: Vec<String>,
        tty: bool,
        user: Option<&str>,
        privileged: bool,
    ) -> Result<ExecSession> {
        check_id(container)?;
        if cmd.is_empty() || cmd.iter().any(|c| c.is_empty()) {
            return Err(DockerError::InvalidParams("cmd 不能为空".into()));
        }
        let created = api(self
            .docker
            .create_exec(
                container,
                CreateExecOptions::<String> {
                    attach_stdin: Some(true),
                    attach_stdout: Some(true),
                    attach_stderr: Some(true),
                    tty: Some(tty),
                    detach_keys: None,
                    env: None,
                    cmd: Some(cmd),
                    privileged: Some(privileged),
                    user: user.map(str::to_string).filter(|u| !u.trim().is_empty()),
                    working_dir: None,
                },
            )
            .await)?;
        match api(self
            .docker
            .start_exec(
                &created.id,
                Some(StartExecOptions { detach: false, tty, output_capacity: None }),
            )
            .await)?
        {
            StartExecResults::Attached { output, input } => Ok(ExecSession {
                exec_id: created.id.clone(),
                output,
                writer: ExecWriter {
                    docker: self.docker.clone(),
                    exec_id: created.id,
                    input: Arc::new(tokio::sync::Mutex::new(input)),
                },
            }),
            StartExecResults::Detached => Err(DockerError::Api(
                "exec 以 Detached 方式启动，无法交互".into(),
            )),
        }
    }
}

