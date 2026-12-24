use super::*;

// ---------- SCP（进程内 SSH mock，exec 真跑 sh/scp） ----------

pub(super) fn ssh_params(server: &mock_ssh::MockSsh) -> lm_ssh::SshParams {
    let mut p = lm_ssh::SshParams::new("127.0.0.1", "tester");
    p.port = server.port();
    p.password = Some("secret".into());
    p.connect_timeout_secs = 10;
    p
}

pub(super) fn ssh_config(root: &Path) -> mock_ssh::MockConfig {
    mock_ssh::MockConfig {
        root: root.to_path_buf(),
        password: Some("secret".into()),
        ..Default::default()
    }
}

#[tokio::test]
pub(super) async fn scp_file_and_dir_via_sftp_and_exec() {
    let root = temp_root("scp");
    let local = temp_root("scp-local");
    let server = mock_ssh::MockSsh::start(ssh_config(&root)).await;
    let client = ScpClient::connect(&ssh_params(&server)).await.unwrap();

    // 单文件上传（SFTP 续传路径）+ 下载
    let src = local.join("f.bin");
    let data = vec![5u8; 60_000];
    std::fs::write(&src, &data).unwrap();
    let n = client.upload(&src, "/f.bin").await.unwrap();
    assert_eq!(n, 60_000);
    assert_eq!(std::fs::read(root.join("f.bin")).unwrap(), data);
    let dst = local.join("dl.bin");
    let n = client.download("/f.bin", &dst).await.unwrap();
    assert_eq!(n, 60_000);
    assert_eq!(std::fs::read(&dst).unwrap(), data);

    // 上传到已存在目录 -> 落 remote/<本地名>
    std::fs::create_dir(root.join("inbox")).unwrap();
    client.upload(&src, "/inbox").await.unwrap();
    assert!(root.join("inbox/f.bin").exists());

    // 目录上传（scp -r -t 协议）+ 目录下载（scp -r -f）
    let tree = local.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("a.txt"), "aaa").unwrap();
    std::fs::write(tree.join("sub/b.txt"), "bbbb").unwrap();
    let result = client
        .upload_cancellable(&tree, "/tree", None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(result.files, 2);
    assert_eq!(result.bytes, 7);
    assert_eq!(std::fs::read(root.join("tree/sub/b.txt")).unwrap(), b"bbbb");

    let back = local.join("back");
    std::fs::create_dir_all(&back).unwrap();
    let result = client
        .download_cancellable("/tree", &back, true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(result.files, 2);
    assert_eq!(std::fs::read(back.join("tree/a.txt")).unwrap(), b"aaa");
    assert_eq!(std::fs::read(back.join("tree/sub/b.txt")).unwrap(), b"bbbb");

    // 错误路径
    assert!(client.upload(&local.join("nope"), "/x").await.is_err());
    assert!(client.download("/nope.bin", &local.join("y.bin")).await.is_err());
    assert!(client
        .download_cancellable("/nope-dir", &back, true, None, |_, _| {})
        .await
        .is_err());

    // 预取消上传
    let cancel = TransferCancel::new();
    cancel.cancel();
    assert!(client
        .upload_cancellable(&src, "/cancel.bin", Some(cancel), |_, _| {})
        .await
        .is_err());

    server.stop().await;

    // 禁用 SFTP subsystem：单文件走 exec 续传（stat/cat/tail/mv）
    let mut cfg = ssh_config(&root);
    cfg.reject_subsystem = true;
    let server = mock_ssh::MockSsh::start(cfg).await;
    let conn = lm_ssh::SshConnection::connect(&ssh_params(&server)).await.unwrap();
    let client = ScpClient::from_connection(conn);
    let src2 = local.join("g.bin");
    std::fs::write(&src2, &data).unwrap();
    // 预置远端 .part 前半 -> exec 续传追加
    std::fs::write(root.join("g.bin.part"), &data[..25_000]).unwrap();
    let n = client.upload(&src2, "/g.bin").await.unwrap();
    assert_eq!(n, 60_000);
    assert_eq!(std::fs::read(root.join("g.bin")).unwrap(), data);
    // 下载 exec 续传：本地 .part 已有前半
    let dst2 = local.join("g-dl.bin");
    std::fs::write(local.join("g-dl.bin.part"), &data[..10_000]).unwrap();
    let n = client.download("/g.bin", &dst2).await.unwrap();
    assert_eq!(n, 60_000);
    assert_eq!(std::fs::read(&dst2).unwrap(), data);
    server.stop().await;

    // from_arc_connection
    let server = mock_ssh::MockSsh::start(ssh_config(&root)).await;
    let conn = std::sync::Arc::new(lm_ssh::SshConnection::connect(&ssh_params(&server)).await.unwrap());
    let client = ScpClient::from_arc_connection(conn);
    client.upload(&src, "/arc.bin").await.unwrap();
    assert!(root.join("arc.bin").exists());
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}
