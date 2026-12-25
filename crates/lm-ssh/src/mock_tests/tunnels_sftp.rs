use super::*;

pub(super) async fn echo_server() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    (addr, task)
}

pub(super) async fn tcp_echo(addr: std::net::SocketAddr, payload: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(payload).await.unwrap();
    let mut buf = vec![0u8; payload.len()];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    buf
}

#[tokio::test]
pub(super) async fn tunnels_local_dynamic_remote() {
    let root = temp_root("tunnel");
    let (echo_addr, _echo) = echo_server().await;
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 参数校验
    assert!(conn.clone().local_forward("127.0.0.1:0", "", 80).await.is_err());
    assert!(conn.clone().local_forward("127.0.0.1:0", "127.0.0.1", 0).await.is_err());
    assert!(conn.clone().local_forward_unix("127.0.0.1:0", "relative.sock").await.is_err());
    assert!(conn.clone().start_local_tunnel("127.0.0.1:0", "", 80).await.is_err());
    assert!(conn.clone().start_remote_tunnel("bad host", 0, "127.0.0.1", 80).await.is_err());
    assert!(conn.clone().start_remote_tunnel("127.0.0.1", 0, "", 80).await.is_err());

    // local_forward 基本转发
    let (addr, task) = conn
        .clone()
        .local_forward("127.0.0.1:0", "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    assert_eq!(tcp_echo(addr, b"local-fwd").await, b"local-fwd");
    task.abort();

    // start_local_tunnel 带统计
    let tunnel = conn
        .clone()
        .start_local_tunnel("127.0.0.1:0", "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    let addr = tunnel.local_addr().unwrap();
    assert!(tunnel.remote_bind().is_none());
    assert_eq!(tcp_echo(addr, b"stats-12345").await, b"stats-12345");
    wait_until(|| tunnel.stats().connections >= 1 && tunnel.stats().bytes_up >= 11).await;
    let status = tunnel.status();
    assert_eq!(status.state, TunnelState::Running);
    assert!(!tunnel.is_stopped());
    assert!(format!("{tunnel:?}").contains("TunnelHandle"));
    tunnel.stop();

    // 目标不可达：连接被关
    let tunnel = conn
        .clone()
        .start_local_tunnel("127.0.0.1:0", "127.0.0.1", 1)
        .await
        .unwrap();
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(tunnel.local_addr().unwrap()).await.unwrap();
        let _ = s.write_all(b"x").await;
        let mut buf = [0u8; 1];
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(n, 0);
    }
    tunnel.stop();

    // dynamic SOCKS5：IPv4 / 域名 / IPv6 目标
    let tunnel = conn.clone().start_dynamic_tunnel("127.0.0.1:0").await.unwrap();
    let socks_addr = tunnel.local_addr().unwrap();
    for target in [
        SocksTarget::V4(echo_addr.port()),
        SocksTarget::Domain(echo_addr.port()),
    ] {
        let mut s = socks5_connect(socks_addr, &target).await;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        s.write_all(b"socks-data").await.unwrap();
        let mut buf = [0u8; 10];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"socks-data");
    }
    // SOCKS5 错误：坏版本、不支持命令、目标被拒
    let reply = socks5_raw(socks_addr, &[0x04, 0x01, 0x00]).await;
    assert!(reply.is_empty() || reply == vec![0x05, 0xFF], "{reply:?}");
    let mut s = tokio::net::TcpStream::connect(socks_addr).await.unwrap();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, [0x05, 0x00]);
    s.write_all(&[0x05, 0x02, 0x00, 0x01, 127, 0, 0, 1, 0, 80]).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x07);
    // 目标端口 1 被 mock 拒绝 -> REP 0x05
    let mut s = tokio::net::TcpStream::connect(socks_addr).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0, 1]).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x05);
    tunnel.stop();

    // remote tunnel：port=0 分配 + 真转发
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", 0, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    let (bind_host, bind_port) = tunnel.remote_bind().unwrap();
    assert_eq!(bind_host, "127.0.0.1");
    assert!(bind_port != 0);
    assert!(tunnel.local_addr().is_none());
    let remote_addr: std::net::SocketAddr = format!("127.0.0.1:{bind_port}").parse().unwrap();
    assert_eq!(tcp_echo(remote_addr, b"remote-fwd").await, b"remote-fwd");
    wait_until(|| tunnel.stats().connections >= 1).await;

    // 重复注册同 bind 报错
    assert!(conn
        .clone()
        .start_remote_tunnel("127.0.0.1", bind_port, "127.0.0.1", echo_addr.port())
        .await
        .is_err());
    tunnel.stop();
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 固定端口 remote tunnel + Drop 清理
    let fixed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", fixed, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    assert_eq!(tunnel.remote_bind().unwrap().1, fixed);
    let remote_addr: std::net::SocketAddr = format!("127.0.0.1:{fixed}").parse().unwrap();
    assert_eq!(tcp_echo(remote_addr, b"fixed").await, b"fixed");
    drop(tunnel);
    tokio::time::sleep(Duration::from_millis(150)).await;
    // Drop 后可重新注册同端口
    let tunnel = conn
        .clone()
        .start_remote_tunnel("127.0.0.1", fixed, "127.0.0.1", echo_addr.port())
        .await
        .unwrap();
    tunnel.stop();

    conn.disconnect().await.unwrap();
    server.stop().await;

    // 服务器拒绝 tcpip_forward
    let mut cfg = pw_config(&root);
    cfg.reject_tcpip_forward = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn
        .clone()
        .start_remote_tunnel("127.0.0.1", 0, "127.0.0.1", echo_addr.port())
        .await
        .is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

pub(super) enum SocksTarget {
    V4(u16),
    Domain(u16),
}

pub(super) async fn socks5_connect(addr: std::net::SocketAddr, target: &SocksTarget) -> tokio::net::TcpStream {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut buf = [0u8; 2];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, [0x05, 0x00]);
    let mut req = vec![0x05, 0x01, 0x00];
    let port = match target {
        SocksTarget::V4(p) => {
            req.extend_from_slice(&[0x01, 127, 0, 0, 1]);
            *p
        }
        SocksTarget::Domain(p) => {
            req.push(0x03);
            req.push(9);
            req.extend_from_slice(b"localhost");
            *p
        }
    };
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut buf = [0u8; 10];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf[1], 0x00, "SOCKS5 REP 应为成功");
    s
}

pub(super) async fn socks5_raw(addr: std::net::SocketAddr, payload: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(payload).await.unwrap();
    let mut buf = [0u8; 2];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .unwrap()
        .unwrap_or(0);
    buf[..n].to_vec()
}

#[cfg(unix)]
#[tokio::test]
pub(super) async fn local_forward_unix_socket() {
    let root = temp_root("unixfwd");
    // 本机 unix echo
    let sock_path = std::path::PathBuf::from(format!("/tmp/lme-{}-{}.sock", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() % 1_000_000).unwrap_or(0)));
    let _ = std::fs::remove_file(&sock_path);
    let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;
    let (addr, task) = conn
        .clone()
        .local_forward_unix("127.0.0.1:0", &sock_path.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(tcp_echo(addr, b"unix-data").await, b"unix-data");
    task.abort();
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
pub(super) async fn sftp_file_ops() {
    let root = temp_root("sftp");
    let local = temp_root("sftp-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 上传往返 + 进度
    let src = local.join("a.bin");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let mut progress = Vec::new();
    let n = conn
        .sftp_upload_with_progress(&src, "/up/a.bin", |t, total| progress.push((t, total)))
        .await
        .unwrap_err();
    // 父目录不存在先报错（mock 不自动建父目录）
    assert!(matches!(n, SshError::Sftp(_)), "{n}");

    conn.sftp_mkdir("/up").await.unwrap();
    assert!(conn.sftp_mkdir("/up").await.is_err());
    let mut progress = Vec::new();
    let n = conn
        .sftp_upload_with_progress(&src, "/up/a.bin", |t, total| progress.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(progress.first(), Some(&(0, data.len() as u64)));
    assert_eq!(progress.last().unwrap().0, data.len() as u64);
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), data);
    assert!(!root.join("up/a.bin.part").exists());

    // 覆盖上传（rename 兜底：目标存在先删后改名）
    std::fs::write(&src, b"short").unwrap();
    conn.sftp_upload(&src, "/up/a.bin").await.unwrap();
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), b"short");

    // 下载往返
    let dst = local.join("nested/b.bin");
    let n = conn.sftp_download("/up/a.bin", &dst).await.unwrap();
    assert_eq!(n, 5);
    assert_eq!(std::fs::read(&dst).unwrap(), b"short");

    // list / stat
    std::fs::write(root.join("up/c.txt"), "ccc").unwrap();
    std::fs::create_dir(root.join("up/sub")).unwrap();
    make_symlink("c.txt", root.join("up/link"));
    let entries = conn.sftp_list("/up").await.unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"a.bin") && names.contains(&"c.txt"));
    let sub = entries.iter().find(|e| e.name == "sub").unwrap();
    assert!(sub.is_dir);
    let link = entries.iter().find(|e| e.name == "link").unwrap();
    assert!(link.is_symlink);
    let st = conn.sftp_stat("/up/c.txt").await.unwrap();
    assert_eq!(st.size, Some(3));
    assert!(st.owner.is_none() || st.owner.as_deref() == Some("mockuser"));
    assert!(st.permissions.unwrap() & 0o777 != 0);
    assert!(conn.sftp_stat("/nope.txt").await.is_err());
    assert!(conn.sftp_list("/nope-dir").await.is_err());

    // chmod / chown
    let mode = conn.sftp_chmod("/up/c.txt", 0o640).await.unwrap();
    assert_eq!(mode, 0o640);
    let (uid, gid) = conn.sftp_chown("/up/c.txt", Some(1000), Some(1000)).await.unwrap();
    assert!(uid.is_some() && gid.is_some());
    assert!(conn.sftp_chmod("/nope.txt", 0o644).await.is_err());

    // rename / copy_remote
    conn.sftp_rename("/up/c.txt", "/up/c2.txt").await.unwrap();
    assert!(root.join("up/c2.txt").exists());
    assert!(conn.sftp_rename("/up/c2.txt", "/up/a.bin").await.is_err());
    let n = conn.sftp_copy_remote("/up/c2.txt", "/up/copy.txt", None, |_, _| {}).await.unwrap();
    assert_eq!(n, 3);
    assert_eq!(std::fs::read(root.join("up/copy.txt")).unwrap(), b"ccc");
    // copy 覆盖已有目标（rename 兜底）
    conn.sftp_copy_remote("/up/c2.txt", "/up/copy.txt", None, |_, _| {}).await.unwrap();
    assert!(conn.sftp_copy_remote("/nope", "/up/x", None, |_, _| {}).await.is_err());

    // remove 递归 + 守卫
    assert!(conn.sftp_remove("/").await.is_err());
    assert!(conn.sftp_remove(".").await.is_err());
    assert!(conn.sftp_remove("..").await.is_err());
    conn.sftp_remove("/up").await.unwrap();
    assert!(!root.join("up").exists());
    assert!(conn.sftp_remove("/up").await.is_err());

    // 上传本地目录 / 不存在文件
    assert!(conn.sftp_upload(&local, "/x.bin").await.is_err());
    assert!(conn.sftp_upload(&local.join("nope"), "/x.bin").await.is_err());
    assert!(conn.sftp_download("/nope.bin", &local.join("y.bin")).await.is_err());

    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
pub(super) async fn sftp_resume_and_cancel() {
    let root = temp_root("sftp-resume");
    let local = temp_root("sftp-resume-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    let data = vec![7u8; 100_000];
    let src = local.join("f.bin");
    std::fs::write(&src, &data).unwrap();

    // 预置远端 .part（前 40000 字节）+ lmmeta -> 续传只补尾巴
    std::fs::write(root.join("f.bin.part"), &data[..40_000]).unwrap();
    let mtime = std::fs::metadata(&src)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        root.join("f.bin.part.lmmeta"),
        serde_json::json!({"size": 100_000, "mtime": mtime}).to_string(),
    )
    .unwrap();
    let n = conn.sftp_upload(&src, "/f.bin").await.unwrap();
    assert_eq!(n, 100_000);
    assert_eq!(std::fs::read(root.join("f.bin")).unwrap(), data);

    // 源变化拒绝拼接
    std::fs::write(root.join("g.bin.part"), &data[..10]).unwrap();
    std::fs::write(
        root.join("g.bin.part.lmmeta"),
        serde_json::json!({"size": 999, "mtime": mtime}).to_string(),
    )
    .unwrap();
    assert!(conn.sftp_upload(&src, "/g.bin").await.is_err());

    // existing > total 拒绝
    std::fs::write(root.join("h.bin.part"), vec![0u8; 100_001]).unwrap();
    assert!(conn.sftp_upload(&src, "/h.bin").await.is_err());

    // 取消保留 .part
    let cancel = TransferCancel::new();
    cancel.cancel();
    let err = conn
        .sftp_upload_cancellable(&src, "/i.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(root.join("i.bin.part").exists());

    // 取消并删 .part
    let cancel = TransferCancel::new();
    cancel.cancel_deleting_part();
    let err = conn
        .sftp_upload_cancellable(&src, "/j.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(!root.join("j.bin.part").exists());

    // 下载续传：本地 .part 已有前半
    std::fs::write(root.join("dl.bin"), &data).unwrap();
    let dst = local.join("dl.bin");
    std::fs::write(local.join("dl.bin.part"), &data[..30_000]).unwrap();
    let remote_mtime = std::fs::metadata(root.join("dl.bin"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        local.join("dl.bin.part.lmmeta"),
        serde_json::json!({"size": 100_000, "mtime": remote_mtime}).to_string(),
    )
    .unwrap();
    let n = conn.sftp_download("/dl.bin", &dst).await.unwrap();
    assert_eq!(n, 100_000);
    assert_eq!(std::fs::read(&dst).unwrap(), data);

    // 下载源变化拒绝
    let dst2 = local.join("dl2.bin");
    std::fs::write(local.join("dl2.bin.part"), &data[..10]).unwrap();
    std::fs::write(
        local.join("dl2.bin.part.lmmeta"),
        serde_json::json!({"size": 555, "mtime": remote_mtime}).to_string(),
    )
    .unwrap();
    assert!(conn.sftp_download("/dl.bin", &dst2).await.is_err());

    // 下载 existing > total 拒绝
    let dst3 = local.join("dl3.bin");
    std::fs::write(local.join("dl3.bin.part"), vec![0u8; 100_001]).unwrap();
    assert!(conn.sftp_download("/dl.bin", &dst3).await.is_err());

    // 下载取消删半成品
    let cancel = TransferCancel::new();
    cancel.cancel_deleting_part();
    let dst4 = local.join("dl4.bin");
    let err = conn
        .sftp_download_cancellable("/dl.bin", &dst4, Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");
    assert!(!local.join("dl4.bin.part").exists());

    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
pub(super) async fn sftp_dir_transfer() {
    let root = temp_root("sftp-dir");
    let local = temp_root("sftp-dir-local");
    let server = MockSsh::start(pw_config(&root)).await;
    let conn = connect_pw(&server).await;

    // 本地目录树：文件 + 子目录 + 空目录 + 链接到文件 + 链接到目录
    let src = local.join("tree");
    std::fs::create_dir_all(src.join("sub/deep")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbb").unwrap();
    std::fs::write(src.join("sub/deep/c.txt"), "cc").unwrap();
    make_symlink(src.join("a.txt"), src.join("link-file"));
    make_symlink(src.join("sub"), src.join("link-dir"));

    let mut last = (0u64, 0u64);
    let stats = conn
        .sftp_upload_dir_with_progress(&src, "/tree", |t, total| last = (t, total))
        .await
        .unwrap();
    assert_eq!(stats.files, 4);
    assert_eq!(stats.bytes, 3 + 4 + 2 + 3);
    assert_eq!(last, (stats.bytes, stats.bytes));
    assert_eq!(std::fs::read(root.join("tree/sub/deep/c.txt")).unwrap(), b"cc");
    assert!(root.join("tree/empty").is_dir());
    assert!(!root.join("tree/link-dir").exists());

    // 下载回来（符号链接跳过）
    make_symlink("a.txt", root.join("tree/remote-link"));
    let dst = local.join("back");
    let stats = conn
        .sftp_download_dir_with_progress("/tree", &dst, |_, _| {})
        .await
        .unwrap();
    assert_eq!(stats.files, 4);
    assert_eq!(std::fs::read(dst.join("sub/b.txt")).unwrap(), b"bbbb");
    assert!(!dst.join("remote-link").exists());

    // 预取消上传目录
    let cancel = TransferCancel::new();
    cancel.cancel();
    let err = conn
        .sftp_upload_dir_cancellable(&src, "/tree2", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::Cancelled), "{err}");

    // 下载不存在目录
    assert!(conn
        .sftp_download_dir_with_progress("/nope", &local.join("x"), |_, _| {})
        .await
        .is_err());

    // mkdir_p 段是文件
    std::fs::write(root.join("afile"), "x").unwrap();
    assert!(conn
        .sftp_upload_dir_with_progress(&src, "/afile/sub", |_, _| {})
        .await
        .is_err());

    conn.disconnect().await.unwrap();
    server.stop().await;

    // 非法条目名（恶意服务器）
    let mut cfg = pw_config(&root);
    cfg.sftp_illegal_name = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn
        .sftp_download_dir_with_progress("/tree", &local.join("y"), |_, _| {})
        .await
        .is_err());
    assert!(conn.sftp_remove("/tree").await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;

    // subsystem 被拒
    let mut cfg = pw_config(&root);
    cfg.reject_subsystem = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    assert!(conn.sftp_list("/").await.is_err());
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
pub(super) async fn sftp_fault_injection() {
    let root = temp_root("sftp-fault");
    let local = temp_root("sftp-fault-local");
    std::fs::write(root.join("r.bin"), vec![3u8; 5000]).unwrap();
    let src = local.join("u.bin");
    std::fs::write(&src, vec![4u8; 5000]).unwrap();

    // write 丢弃 -> 上传校验失败
    let mut cfg = pw_config(&root);
    cfg.sftp_drop_writes = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let err = conn.sftp_upload(&src, "/u.bin").await.err().unwrap();
    assert!(err.to_string().contains("校验"), "{err}");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // stat size 谎报 -> 下载校验失败
    let mut cfg = pw_config(&root);
    cfg.sftp_size_override = Some(9999);
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let err = conn.sftp_download("/r.bin", &local.join("r.bin")).await.err().unwrap();
    assert!(err.to_string().contains("校验"), "{err}");
    conn.disconnect().await.unwrap();
    server.stop().await;

    // size 未知（omit）-> 下载按流读完
    let mut cfg = pw_config(&root);
    cfg.sftp_omit_size = true;
    let server = MockSsh::start(cfg).await;
    let conn = connect_pw(&server).await;
    let n = conn.sftp_download("/r.bin", &local.join("r2.bin")).await.unwrap();
    assert_eq!(n, 5000);
    let st = conn.sftp_stat("/r.bin").await.unwrap();
    assert_eq!(st.size, None);
    conn.disconnect().await.unwrap();
    server.stop().await;
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}
