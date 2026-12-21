//! 命令层分组：docker（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

/// Docker 连接参数统一构建：extra.ssh 有 host 时走 SSH 跳板隧道
/// （转发远端 docker.sock 或 Docker TCP），否则按 host 直连 socket/TCP。
/// 约定细节见 lm_docker::DockerParams::from_asset_parts。
pub(crate) fn docker_params(asset: &Asset) -> lm_docker::DockerParams {
    lm_docker::DockerParams::from_asset_parts(asset.host.as_deref(), asset.port, &asset.extra)
}

#[tauri::command]
pub(crate) async fn docker_containers(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.list_containers(true).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_images(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.list_images(true).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_container_action(state: State<'_, AppState>, asset: Asset, id: String, action: String) -> Result<(), String> {
    let client = docker_client_cached(&state, &asset).await?;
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
    let client = docker_client_cached(&state, &asset).await?;
    client.container_logs(&id, &tail).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_rename_container(state: State<'_, AppState>, asset: Asset, id: String, new_name: String) -> Result<(), String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.rename_container(&id, &new_name).await.map_err(friendly)
}


#[tauri::command]
pub(crate) async fn docker_networks(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.list_networks().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_volumes(state: State<'_, AppState>, asset: Asset) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.list_volumes().await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_image_pull(state: State<'_, AppState>, asset: Asset, image: String) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.pull_image(&image).await.map_err(friendly)
}

#[tauri::command]
pub(crate) async fn docker_image_remove(state: State<'_, AppState>, asset: Asset, image: String) -> Result<serde_json::Value, String> {
    let client = docker_client_cached(&state, &asset).await?;
    client.remove_image(&image, false).await.map_err(friendly)
}


// ---- Docker stats/网络卷增删/exec/Compose ----
pub(crate) async fn docker_client(
    state: &State<'_, AppState>,
    asset: &Asset,
) -> Result<Arc<lm_docker::DockerClient>, String> {
    docker_client_cached(state, asset).await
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
                Ok(Some(bytes)) => { let _ = app.emit("docker-exec-data", TerminalData { session_id: sid.clone(), data: String::from_utf8_lossy(&bytes).into_owned() }); }
                _ => {
                    let _ = app.emit("docker-exec-data", TerminalData { session_id: sid.clone(), data: "\r\n[控制台已结束]\r\n".into() });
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
/// B16: Compose 仅操作本机 Docker CLI 上下文；取消键用独立 task id，避免同路径并发互踩。
#[tauri::command]
pub(crate) async fn compose_action(state: State<'_, AppState>, path: String, action: String) -> Result<String, String> {
    let act = match action.as_str() {
        "up" => lm_docker::ComposeAction::Up,
        "down" => lm_docker::ComposeAction::Down,
        "restart" => lm_docker::ComposeAction::Restart,
        "stop" => lm_docker::ComposeAction::Stop,
        "pull" => lm_docker::ComposeAction::Pull,
        "ps" => lm_docker::ComposeAction::Ps,
        "logs" => lm_docker::ComposeAction::Logs,
        other => return Err(format!("未知 Compose 操作 {other}")),
    };
    let params = lm_docker::ComposeParams { compose_file: path.clone(), project_name: None, detach: true, remove_volumes: false, services: vec![] };
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    static COMPOSE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let task_id = format!(
        "{}#{}",
        path,
        COMPOSE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    state.compose_cancels.lock().map_err(friendly)?.insert(task_id.clone(), flag.clone());
    // 兼容旧前端按 path 取消：同时登记 path → 最新任务
    state.compose_cancels.lock().map_err(friendly)?.insert(path.clone(), flag.clone());
    let result = lm_docker::run_compose_cancellable(&params, act, Some(flag)).await;
    if let Ok(mut map) = state.compose_cancels.lock() {
        map.remove(&task_id);
        map.remove(&path);
    }
    let out = result.map_err(|e| {
        format!(
            "Compose 操作失败（本机 Docker CLI 上下文，与界面所选远程 Docker 连接无关）：{e}"
        )
    })?;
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
