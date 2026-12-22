//! 真 Docker daemon 联调（默认忽略，需显式开启）：
//!
//! ```sh
//! LM_DOCKER_LIVE_SOCKET=/tmp/lmdesk-p26/docker.sock \
//! LM_DOCKER_LIVE_IMAGE=lmdesk-busybox:test \
//! cargo test -p lm-docker --test live_daemon -- --ignored --nocapture
//! ```
//!
//! 镜像须已存在于 daemon（本机无 registry 时可用 `docker import` 导入
//! busybox rootfs）。覆盖 ping/version、镜像/容器/网络/卷列表、
//! 创建并启动、inspect、日志、exec、stats、重启、停止、再启动、删除、
//! 卷创建/删除。网络创建依赖 bridge/iptables，受限环境可能失败，
//! 故只验列表（创建在 mock_daemon 协议级测试覆盖）。

use lm_docker::{CreateContainerParams, DockerClient, DockerEndpoint, DockerParams};

fn live_params() -> Option<(DockerParams, String)> {
    // 优先 TCP（远端 daemon 经 SSH 隧道转发时用 LM_DOCKER_LIVE_TCP=127.0.0.1:2375），
    // 否则 Unix socket。
    let endpoint = if let Ok(addr) = std::env::var("LM_DOCKER_LIVE_TCP") {
        DockerEndpoint::Tcp { addr }
    } else {
        DockerEndpoint::UnixSocket {
            path: std::env::var("LM_DOCKER_LIVE_SOCKET").ok()?,
        }
    };
    let image = std::env::var("LM_DOCKER_LIVE_IMAGE")
        .unwrap_or_else(|_| "lmdesk-busybox:test".to_string());
    Some((
        DockerParams {
            endpoint,
            ..Default::default()
        },
        image,
    ))
}

#[tokio::test]
#[ignore = "需要真 Docker daemon：设 LM_DOCKER_LIVE_SOCKET 后 --ignored 运行"]
async fn live_daemon_container_lifecycle() {
    let Some((params, image)) = live_params() else {
        panic!("未设 LM_DOCKER_LIVE_SOCKET");
    };
    let client = DockerClient::connect(&params).await.expect("connect+ping");
    let ping = client.ping().await.expect("ping");
    assert!(ping.contains("OK"), "ping={ping}");
    let version = client.version().await.expect("version");
    assert!(
        version.get("Version").and_then(|v| v.as_str()).is_some(),
        "version={version}"
    );
    println!("daemon version: {}", version["Version"]);

    let images = client.list_images(false).await.expect("list_images");
    assert!(
        images.to_string().contains(&image),
        "镜像 {image} 应已在 daemon 中: {images}"
    );
    let networks = client.list_networks().await.expect("list_networks");
    assert!(networks.as_array().is_some_and(|a| !a.is_empty()));
    client.list_volumes().await.expect("list_volumes");

    let name = format!("lmdesk-live-{}", std::process::id());
    // 清掉同名残留（上次联调中断）
    let _ = client.remove_container(&name, true, true).await;
    let created = client
        .create_and_start_container(&CreateContainerParams {
            image: image.clone(),
            name: Some(name.clone()),
            command: vec![
                "/bin/sh".into(),
                "-c".into(),
                "echo lmdesk-live-started; sleep 60".into(),
            ],
            ..Default::default()
        })
        .await
        .expect("create_and_start");
    let id = created["id"].as_str().expect("container id").to_string();
    println!("container: {id}");

    // 无论后续断言成败都清理容器
    let result: std::result::Result<(), Box<dyn std::error::Error>> = async {
        let containers = client.list_containers(false).await?;
        assert!(
            containers.to_string().contains(&name),
            "运行中列表应含 {name}: {containers}"
        );
        let inspect = client.inspect_container(&id).await?;
        assert_eq!(inspect["State"]["Running"], serde_json::json!(true));

        // 日志（等 echo 落盘）
        let mut logs = String::new();
        for _ in 0..20 {
            logs = client.container_logs(&id, "50").await?;
            if logs.contains("lmdesk-live-started") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        assert!(logs.contains("lmdesk-live-started"), "logs={logs:?}");

        // exec 需要 setns 进容器命名空间；受限环境（如本机 seccomp 拦 setns）
        // 设 LM_DOCKER_LIVE_EXPECT_EXEC=0 跳过断言并打印真实错误，不假装通过。
        let exec_result = client.exec(&id, vec!["/bin/echo".into(), "exec-ok".into()]).await;
        // bollard exec 流可能把 runtime 错误当输出返回而非 Err，一并识别
        let exec_ok = matches!(&exec_result, Ok(out) if out.contains("exec-ok"));
        if !exec_ok {
            if std::env::var("LM_DOCKER_LIVE_EXPECT_EXEC").as_deref() == Ok("0") {
                println!("exec 在此环境不可用（已显式豁免）: {exec_result:?}");
            } else {
                panic!("exec 应输出 exec-ok: {exec_result:?}");
            }
        }

        let stats = client.container_stats(&id).await?;
        assert!(stats.get("cpu_stats").is_some(), "stats={stats}");

        client.restart_container(&id, 2).await?;
        let inspect = client.inspect_container(&id).await?;
        assert_eq!(inspect["State"]["Running"], serde_json::json!(true));

        client.stop_container(&id, 2).await?;
        let inspect = client.inspect_container(&id).await?;
        assert_eq!(inspect["State"]["Running"], serde_json::json!(false));

        client.start_container(&id).await?;
        let inspect = client.inspect_container(&id).await?;
        assert_eq!(inspect["State"]["Running"], serde_json::json!(true));
        client.stop_container(&id, 2).await?;

        // 卷创建/查看/删除
        let vol = format!("lmdesk-live-vol-{}", std::process::id());
        let _ = client.remove_volume(&vol, true).await;
        client.create_volume(&vol).await?;
        let inspected = client.inspect_volume(&vol).await?;
        assert_eq!(inspected["Name"], serde_json::json!(vol));
        client.remove_volume(&vol, false).await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    }
    .await;
    let _ = client.remove_container(&id, true, true).await;
    result.expect("live lifecycle");
    let containers = client.list_containers(true).await.expect("list after rm");
    assert!(!containers.to_string().contains(&name), "容器应已删除");
}
