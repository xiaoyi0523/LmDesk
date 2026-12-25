//! 命令层分组：docker（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

/// Docker 连接参数统一构建：extra.ssh 有 host 时走 SSH 跳板隧道
/// （转发远端 docker.sock 或 Docker TCP），否则按 host 直连 socket/TCP。
/// 约定细节见 lm_docker::DockerParams::from_asset_parts。
pub(crate) fn docker_params(asset: &Asset) -> lm_docker::DockerParams {
    let mut params = lm_docker::DockerParams::from_asset_parts(asset.host.as_deref(), asset.port, &asset.extra);
    // SSH 跳板主机密钥真校验（信任库策略注入）
    if let Some(ssh) = &mut params.ssh {
        let store = load_host_key_store();
        ssh.host_key_policy = match store.find(&ssh.host, ssh.port) {
            Some(record) => lm_ssh::HostKeyPolicy::Strict { expected_fingerprint: record.fingerprint.clone() },
            None => lm_ssh::HostKeyPolicy::RejectAll,
        };
    }
    params
}

#[tauri::command]
pub(crate) async fn docker_containers(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.list_containers(true).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_images(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.list_images(true).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_container_action(state: State<'_, AppState>, asset: Asset, id: String, action: String) -> Result<(), String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    match action.as_str() {
        "start" => client.start_container(&id).await,
        "stop" => client.stop_container(&id, 10).await,
        "restart" => client.restart_container(&id, 10).await,
        "remove" => client.remove_container(&id, false, false).await,
        "pause" => client.pause_container(&id).await,
        "unpause" => client.unpause_container(&id).await,
        other => return Err(format!("未知容器操作 {other}")),
    }
    .map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_container_logs(state: State<'_, AppState>, asset: Asset, id: String, tail: String) -> Result<String, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.container_logs(&id, &tail).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_rename_container(state: State<'_, AppState>, asset: Asset, id: String, new_name: String) -> Result<(), String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.rename_container(&id, &new_name).await.map_err(friendly)
}


#[tauri::command]
pub(crate) async fn docker_networks(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.list_networks().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_volumes(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.list_volumes().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_image_pull(state: State<'_, AppState>, asset: Asset, image: String) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.pull_image(&image).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_image_remove(state: State<'_, AppState>, asset: Asset, image: String) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(state.inner(), &asset).await?;
    client.remove_image(&image, false).await.map_err(friendly)
}


// ---- Docker stats/网络卷增删/exec/Compose ----
pub(crate) async fn docker_client(
    state: &State<'_, AppState>,
    asset: &Asset,
) -> Result<Arc<lm_docker::DockerClient>, String> {
    docker_client_cached(state.inner(), asset).await
}
#[tauri::command]
pub(crate) async fn docker_stats(state: State<'_, AppState>, asset: Asset, id: String) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.container_stats(&id).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_network_create(state: State<'_, AppState>, asset: Asset, name: String) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.create_network(&name).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_network_remove(state: State<'_, AppState>, asset: Asset, id: String) -> Result<(), String> {
    docker_client(&state, &asset).await?.remove_network(&id).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_volume_create(state: State<'_, AppState>, asset: Asset, name: String) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.create_volume(&name).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_volume_remove(state: State<'_, AppState>, asset: Asset, name: String) -> Result<(), String> {
    docker_client(&state, &asset).await?.remove_volume(&name, false).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_container_commit(state: State<'_, AppState>, asset: Asset, id: String, repo: String, tag: String, comment: String, author: String, pause: bool) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.commit_container(&id, &repo, &tag, &comment, &author, pause).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_image_tag(state: State<'_, AppState>, asset: Asset, image: String, repo: String, tag: String) -> Result<(), String> {
    docker_client(&state, &asset).await?.tag_image(&image, &repo, &tag).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_image_push(state: State<'_, AppState>, asset: Asset, image: String, auth: Option<lm_docker::RegistryAuth>) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.push_image(&image, auth.as_ref()).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_image_export(state: State<'_, AppState>, asset: Asset, image: String, path: String) -> Result<u64, String> {
    docker_client(&state, &asset).await?.export_image_to_file(&image, &path).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_image_import(state: State<'_, AppState>, asset: Asset, path: String) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.import_image_from_file(&path).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_prune_images(state: State<'_, AppState>, asset: Asset, all_unused: bool) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.prune_images(all_unused).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_prune_volumes(state: State<'_, AppState>, asset: Asset, all: bool) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.prune_volumes(all).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_container_create_start(state: State<'_, AppState>, asset: Asset, params: lm_docker::CreateContainerParams) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.create_and_start_container(&params).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_volume_browse(state: State<'_, AppState>, asset: Asset, name: String, path: String) -> Result<serde_json::Value, String> {
    docker_client(&state, &asset).await?.browse_volume(&name, &path).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_exec_open(app: tauri::AppHandle, state: State<'_, AppState>, asset: Asset, id: String, cols: u32, rows: u32, shell: Option<String>, user: Option<String>, privileged: Option<bool>) -> Result<String, String> {
    let client = docker_client(&state, &asset).await?;
    let shell = shell.filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let mut session = client.exec_session_opts(&id, vec![shell], true, user.as_deref(), privileged.unwrap_or(false)).await.map_err(friendly)?;
    // B17: 毫秒 + 序号，避免与并发打开撞键；结束时清映射
    static EXEC_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let session_id = format!("exec-{}-{}", millis, EXEC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    state.execs.lock().map_err(friendly)?.insert(session_id.clone(), session.writer());
    let sid = session_id.clone();
    let state_for_cleanup = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _client = client;
        let w = session.writer(); let _ = w.resize(cols.max(1), rows.max(1)).await; drop(w);
        loop {
            match session.read().await {
                Ok(Some(bytes)) => { let _ = app.emit("docker-exec-data", TerminalData { session_id: sid.clone(), client_session_id: String::new(), data: String::from_utf8_lossy(&bytes).into_owned() }); }
                _ => {
                    let _ = app.emit("docker-exec-data", TerminalData { session_id: sid.clone(), client_session_id: String::new(), data: "\r\n[控制台已结束]\r\n".into() });
                    if let Ok(mut map) = state_for_cleanup.execs.lock() { map.remove(&sid); }
                    break;
                }
            }
        }
    });
    Ok(session_id)
}
#[tauri::command]
pub(crate) async fn docker_exec_write(state: State<'_, AppState>, session_id: String, data: String) -> Result<(), String> {
    let w = state.execs.lock().map_err(friendly)?.get(&session_id).cloned().ok_or("控制台会话不存在")?;
    w.write(data.as_bytes()).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_exec_resize(state: State<'_, AppState>, session_id: String, cols: u32, rows: u32) -> Result<(), String> {
    let w = state.execs.lock().map_err(friendly)?.get(&session_id).cloned().ok_or("控制台会话不存在")?;
    w.resize(cols, rows).await.map_err(friendly)
}
#[tauri::command]
pub(crate) async fn docker_exec_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let w = state.execs.lock().map_err(friendly)?.remove(&session_id);
    if let Some(w) = w { w.close().await.map_err(friendly)?; }
    Ok(())
}
#[tauri::command]
pub(crate) fn compose_read(path: String) -> Result<String, String> { lm_docker::read_compose_file(&path).map_err(friendly) }
#[tauri::command]
pub(crate) fn compose_write(path: String, content: String) -> Result<(), String> { lm_docker::write_compose_file(&path, &content).map_err(friendly) }
/// Compose 执行：支持完整参数（项目名/多文件/profile/env/服务/策略/
/// 删卷删镜像/context/docker_host 远程目标），流式行事件 compose-output，
/// 取消回滚本次新建资源（up）。options 为 ComposeParams 的部分字段 JSON，
/// compose_file 以 path 为准；asset 可选（绑定 Docker 连接时自动推导
/// context/docker_host 与 registry 代理环境）。
#[tauri::command]
pub(crate) async fn compose_action<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    path: String,
    action: String,
    options: Option<serde_json::Value>,
    asset: Option<Asset>,
) -> Result<String, String> {
    let act = match action.as_str() {
        "up" => lm_docker::ComposeAction::Up,
        "down" => lm_docker::ComposeAction::Down,
        "restart" => lm_docker::ComposeAction::Restart,
        "stop" => lm_docker::ComposeAction::Stop,
        "start" => lm_docker::ComposeAction::Start,
        "pull" => lm_docker::ComposeAction::Pull,
        "build" => lm_docker::ComposeAction::Build,
        "ps" => lm_docker::ComposeAction::Ps,
        "logs" => lm_docker::ComposeAction::Logs,
        "config" => lm_docker::ComposeAction::Config,
        other => return Err(format!("未知 Compose 操作 {other}")),
    };
    let mut params = lm_docker::ComposeParams {
        compose_file: path.clone(),
        ..Default::default()
    };
    if let Some(opts) = options {
        let mut value = serde_json::to_value(&params).unwrap_or_default();
        if let (Some(dst), Some(src)) = (value.as_object_mut(), opts.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        params = serde_json::from_value(value).map_err(|e| format!("Compose 参数无效: {e}"))?;
        params.compose_file = path.clone();
    }
    // 绑定 Docker 连接：推导远程目标与 registry 代理
    if let Some(asset) = &asset {
        let dp = docker_params(asset);
        if params.docker_host.is_none() && params.context.is_none() {
            match &dp.endpoint {
                lm_docker::DockerEndpoint::Tcp { addr } => {
                    params.docker_host = Some(format!("tcp://{addr}"));
                }
                lm_docker::DockerEndpoint::Ssh { addr } => {
                    params.docker_host = Some(addr.clone());
                }
                lm_docker::DockerEndpoint::UnixSocket { path: sock } if sock != "/var/run/docker.sock" => {
                    params.docker_host = Some(format!("unix://{sock}"));
                }
                _ => {}
            }
            if let Some(ssh) = &dp.ssh {
                params.docker_host = Some(format!("ssh://{}@{}:{}", ssh.username, ssh.host, ssh.port));
            }
        }
        if let Some(proxy) = &dp.registry_proxy {
            for (k, v) in proxy.env_vars() {
                params.env.entry(k).or_insert(v);
            }
        }
    }
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    static COMPOSE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let task_id = format!(
        "{}#{}",
        path,
        COMPOSE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    state.compose_cancels.lock().map_err(friendly)?.insert(task_id.clone(), flag.clone());
    state.compose_cancels.lock().map_err(friendly)?.insert(path.clone(), flag.clone());
    let app2 = app.clone();
    let task2 = task_id.clone();
    let on_line: lm_docker::ComposeLineCallback = std::sync::Arc::new(move |kind, line| {
        let _ = app2.emit("compose-output", serde_json::json!({
            "task_id": task2, "kind": kind, "line": line,
        }));
    });
    let result = lm_docker::run_compose_streaming(&params, act, Some(flag), Some(on_line)).await;
    if let Ok(mut map) = state.compose_cancels.lock() {
        map.remove(&task_id);
        map.remove(&path);
    }
    let out = result.map_err(friendly)?;
    Ok(format!("{}{}", out.stdout, out.stderr))
}
#[tauri::command]
pub(crate) fn compose_cancel(state: State<'_, AppState>, path: String) -> Result<bool, String> {
    let map = state.compose_cancels.lock().map_err(friendly)?;
    // 取消 path 本身，或 path#* 任务
    let mut hit = false;
    for (k, flag) in map.iter() {
        if k == &path || k.starts_with(&(path.clone() + "#")) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            hit = true;
        }
    }
    Ok(hit)
}
