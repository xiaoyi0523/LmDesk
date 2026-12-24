//! lm-transfer 补测：落盘 FTP/FTPS mock、代理、GBK 原始路径、
//! SCP 经进程内 SSH mock、纯函数与本地文件往返。

mod common;
#[path = "common/mock_ssh.rs"]
#[allow(dead_code)]
mod mock_ssh;

use common::*;
use lm_transfer::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// 跨平台建符号链接（Windows 需按目标类型选 file/dir）
fn make_symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target.as_ref(), link.as_ref()).unwrap();
    #[cfg(windows)]
    {
        let target_abs = if target.as_ref().is_absolute() {
            target.as_ref().to_path_buf()
        } else {
            link.as_ref().parent().map(|p| p.join(target.as_ref())).unwrap_or_else(|| target.as_ref().to_path_buf())
        };
        if target_abs.is_dir() {
            std::os::windows::fs::symlink_dir(target.as_ref(), link.as_ref()).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target.as_ref(), link.as_ref()).unwrap();
        }
    }
}

fn temp_root(tag: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lm-transfer-{tag}-{}-{n}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ftp_config(root: &Path) -> FtpMockConfig {
    FtpMockConfig {
        root: root.to_path_buf(),
        username: "tester".into(),
        password: "secret".into(),
        feat_mlsd: true,
        feat_utf8: true,
        ..Default::default()
    }
}

fn ftp_params(server: &FtpMock) -> FtpParams {
    FtpParams {
        host: "127.0.0.1".into(),
        port: server.port(),
        username: "tester".into(),
        password: "secret".into(),
        connect_timeout_secs: 10,
        read_timeout_secs: 10,
        write_timeout_secs: 10,
        ..Default::default()
    }
}

#[tokio::test]
async fn ftp_file_ops_mlsd() {
    let root = temp_root("ftp");
    let local = temp_root("ftp-local");
    let server = FtpMock::start(ftp_config(&root)).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();

    // 上传/下载往返 + 进度
    let src = local.join("a.bin");
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    client.mkdir("/up").await.unwrap();
    assert!(client.mkdir("/up").await.is_err());
    let mut progress = Vec::new();
    let n = client
        .upload_with_progress(&src, "/up/a.bin", |t, total| progress.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(progress.last().unwrap().0, data.len() as u64);
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), data);

    // 覆盖上传
    std::fs::write(&src, b"short").unwrap();
    client.upload(&src, "/up/a.bin").await.unwrap();
    assert_eq!(std::fs::read(root.join("up/a.bin")).unwrap(), b"short");

    let dst = local.join("nested/b.bin");
    let n = client.download("/up/a.bin", &dst).await.unwrap();
    assert_eq!(n, 5);
    assert_eq!(std::fs::read(&dst).unwrap(), b"short");

    // list MLSD / entries / dir_size / stat_text / cwd / size_of
    std::fs::write(root.join("up/c.txt"), "ccc").unwrap();
    std::fs::create_dir(root.join("up/sub")).unwrap();
    std::fs::write(root.join("up/sub/d.txt"), "dddd").unwrap();
    let entries = client.list_entries(Some("/up")).await.unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"a.bin") && names.contains(&"c.txt") && names.contains(&"sub"));
    let sub = entries.iter().find(|e| e.name == "sub").unwrap();
    assert!(sub.is_dir);
    let lines = client.list(Some("/up")).await.unwrap();
    assert!(!lines.is_empty());
    assert_eq!(client.dir_size("/up", true).await.unwrap(), 5 + 3 + 4);
    assert_eq!(client.dir_size("/up/c.txt", false).await.unwrap(), 3);
    let stat = client.stat_text("/up/c.txt", false).await.unwrap();
    assert!(stat.contains("/up/c.txt|3|文件"), "{stat}");
    let stat = client.stat_text("/up", true).await.unwrap();
    assert!(stat.contains("目录"), "{stat}");
    assert_eq!(client.size_of("/up/c.txt").await.unwrap(), 3);
    assert!(client.size_of("/nope.txt").await.is_err());
    client.cwd("/up").await.unwrap();
    let entries = client.list_entries(None).await.unwrap();
    assert!(entries.iter().any(|e| e.name == "c.txt"));
    client.cwd("/").await.unwrap();
    assert!(client.cwd("/nope-dir").await.is_err());
    assert!(client.list_entries(Some("/nope-dir")).await.is_err());

    // rename / chmod / create_file / copy / move
    client.rename("/up/c.txt", "/up/c2.txt").await.unwrap();
    assert!(client.rename("/up/c2.txt", "/up/c2.txt").await.is_err());
    assert!(client.rename("/nope", "/up/x").await.is_err());
    client.chmod("/up/c2.txt", 0o640).await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(root.join("up/c2.txt")).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(client.chmod("/up/c2.txt", 0o10000).await.is_err());
    client.create_file("/up/new.txt").await.unwrap();
    assert!(root.join("up/new.txt").exists());
    assert!(client.create_file("/up/new.txt").await.is_err());
    client.copy("/up/c2.txt", "/up/copy.txt", false).await.unwrap();
    assert_eq!(std::fs::read(root.join("up/copy.txt")).unwrap(), b"ccc");
    client.copy("/up/sub", "/up/sub-copy", true).await.unwrap();
    assert_eq!(std::fs::read(root.join("up/sub-copy/d.txt")).unwrap(), b"dddd");
    client.move_remote("/up/copy.txt", "/up/moved.txt").await.unwrap();
    assert!(root.join("up/moved.txt").exists());
    client.mkdir_p("/deep/nested/dir").await.unwrap();
    assert!(root.join("deep/nested/dir").is_dir());
    client.mkdir_p("/deep/nested/dir").await.unwrap();

    // remove 递归与守卫
    assert!(client.remove("/", true, true).await.is_err());
    assert!(client.remove(".", true, true).await.is_err());
    assert!(client.remove("..", true, true).await.is_err());
    client.remove("/up/sub-copy", true, true).await.unwrap();
    assert!(!root.join("up/sub-copy").exists());
    client.remove_file("/up/moved.txt").await.unwrap();
    assert!(client.remove_file("/up/moved.txt").await.is_err());
    client.remove_dir("/deep/nested/dir").await.unwrap();
    assert!(client.remove_dir("/up").await.is_err());

    // 上传本地目录/不存在、下载不存在
    assert!(client.upload(&local, "/x.bin").await.is_err());
    assert!(client.upload(&local.join("nope"), "/x.bin").await.is_err());
    assert!(client.download("/nope.bin", &local.join("y.bin")).await.is_err());

    client.quit().await.unwrap();
    server.stop();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn ftp_list_fallback_and_resume() {
    let root = temp_root("ftp-list");
    let local = temp_root("ftp-list-local");
    std::fs::write(root.join("f.txt"), "hello").unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();

    // 无 MLSD 宣告 -> LIST
    let mut cfg = ftp_config(&root);
    cfg.feat_mlsd = false;
    let server = FtpMock::start(cfg).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(entries.iter().any(|e| e.name == "f.txt" && e.size == Some(5)));
    assert!(entries.iter().any(|e| e.name == "dir" && e.is_dir));
    client.quit().await.unwrap();
    server.stop();

    // MLSD 宣告但拒绝 -> 回退 LIST
    let mut cfg = ftp_config(&root);
    cfg.reject_mlsd = true;
    let server = FtpMock::start(cfg).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(entries.iter().any(|e| e.name == "f.txt"));
    client.quit().await.unwrap();
    server.stop();

    // FEAT 拒绝
    let mut cfg = ftp_config(&root);
    cfg.reject_feat = true;
    let server = FtpMock::start(cfg).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(entries.iter().any(|e| e.name == "f.txt"));
    client.quit().await.unwrap();
    server.stop();

    // 续传：上传 APPE / 下载 REST / existing>total 拒绝 / 取消删 part
    let server = FtpMock::start(ftp_config(&root)).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();
    let data = vec![8u8; 80_000];
    let src = local.join("r.bin");
    std::fs::write(&src, &data).unwrap();
    std::fs::write(root.join("r.bin.part"), &data[..30_000]).unwrap();
    let n = client.upload(&src, "/r.bin").await.unwrap();
    assert_eq!(n, 80_000);
    assert_eq!(std::fs::read(root.join("r.bin")).unwrap(), data);

    std::fs::write(root.join("big.bin.part"), vec![0u8; 80_001]).unwrap();
    assert!(client.upload(&src, "/big.bin").await.is_err());

    let dst = local.join("dl.bin");
    std::fs::write(local.join("dl.bin.part"), &data[..20_000]).unwrap();
    let n = client.download("/r.bin", &dst).await.unwrap();
    assert_eq!(n, 80_000);
    assert_eq!(std::fs::read(&dst).unwrap(), data);

    let dst2 = local.join("dl2.bin");
    std::fs::write(local.join("dl2.bin.part"), vec![0u8; 80_001]).unwrap();
    assert!(client.download("/r.bin", &dst2).await.is_err());

    // 取消保留 part / 删 part
    let cancel = TransferCancel::new();
    cancel.cancel();
    let err = client
        .upload_cancellable(&src, "/c1.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, TransferError::Cancelled), "{err}");
    assert!(root.join("c1.bin.part").exists());
    let cancel = TransferCancel::new();
    cancel.cancel_deleting_part();
    let err = client
        .upload_cancellable(&src, "/c2.bin", Some(cancel), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, TransferError::Cancelled), "{err}");
    assert!(!root.join("c2.bin.part").exists());

    client.quit().await.unwrap();
    server.stop();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn ftp_dir_transfer_and_compress() {
    let root = temp_root("ftp-dir");
    let local = temp_root("ftp-dir-local");
    let server = FtpMock::start(ftp_config(&root)).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();

    let src = local.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbb").unwrap();
    let stats = client
        .upload_dir_with_progress(&src, "/tree", |_, _| {})
        .await
        .unwrap();
    assert_eq!(stats.files, 2);
    assert_eq!(stats.bytes, 7);
    assert_eq!(std::fs::read(root.join("tree/sub/b.txt")).unwrap(), b"bbbb");

    let dst = local.join("back");
    let stats = client
        .download_dir_with_progress("/tree", &dst, |_, _| {})
        .await
        .unwrap();
    assert_eq!(stats.files, 2);
    assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"aaa");

    // 预取消目录上传/下载
    let cancel = TransferCancel::new();
    cancel.cancel();
    assert!(client
        .upload_dir_cancellable(&src, "/tree2", Some(cancel), |_, _| {})
        .await
        .is_err());
    let cancel = TransferCancel::new();
    cancel.cancel();
    assert!(client
        .download_dir_cancellable("/tree", &local.join("back2"), Some(cancel), |_, _| {})
        .await
        .is_err());
    assert!(client
        .download_dir_with_progress("/nope", &local.join("x"), |_, _| {})
        .await
        .is_err());

    // compress / decompress / compress_multi（FTP 下载本地压再上传）
    let archive = client.compress("/tree", true).await.unwrap();
    assert!(root.join(archive.trim_start_matches('/')).exists(), "{archive}");
    let out = client.decompress(&archive, Some("/extracted")).await.unwrap();
    assert!(root.join(out.trim_start_matches('/')).exists(), "{out}");
    let multi = client
        .compress_multi(
            &[("/tree/a.txt".into(), false), ("/tree/sub/b.txt".into(), false)],
            "/multi.zip",
            ArchiveFormat::Zip,
            None,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert!(client
        .compress_multi(&[], "/x.zip", ArchiveFormat::Zip, None, None, |_, _| {})
        .await
        .is_err());
    assert!(root.join(multi.trim_start_matches('/')).exists(), "{multi}");
    let single = client
        .compress_with_format("/tree/a.txt", false, ArchiveFormat::Gz, Some(6))
        .await
        .unwrap();
    assert!(single.ends_with(".gz"), "{single}");
    assert!(client
        .compress_with_format("/tree", true, ArchiveFormat::Gz, None)
        .await
        .is_err());
    assert!(client.decompress("/tree/a.txt", None).await.is_err());

    client.quit().await.unwrap();
    server.stop();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn ftp_connect_errors() {
    let root = temp_root("ftp-err");
    // 登录失败
    let mut cfg = ftp_config(&root);
    cfg.login_fail = true;
    let server = FtpMock::start(cfg).await;
    assert!(FtpClient::connect(&ftp_params(&server)).await.is_err());
    server.stop();

    // 欢迎语多行
    let mut cfg = ftp_config(&root);
    cfg.multiline_welcome = true;
    let server = FtpMock::start(cfg).await;
    let mut client = FtpClient::connect(&ftp_params(&server)).await.unwrap();
    client.quit().await.unwrap();
    server.stop();

    // 连接拒绝
    let mut params = FtpParams {
        host: "127.0.0.1".into(),
        port: 1,
        username: "tester".into(),
        password: "secret".into(),
        connect_timeout_secs: 2,
        ..Default::default()
    };
    assert!(FtpClient::connect(&params).await.is_err());
    // 参数校验
    params.port = 21;
    params.host = "".into();
    assert!(FtpClient::connect(&params).await.is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ftp_raw_gbk_and_active() {
    let root = temp_root("ftp-gbk");
    let local = temp_root("ftp-gbk-local");
    std::fs::write(root.join("中文文件.txt"), "gbk-content").unwrap();
    let mut cfg = ftp_config(&root);
    cfg.gbk_names = true;
    let server = FtpMock::start(cfg).await;
    let mut params = ftp_params(&server);
    params.encoding = "gbk".into();
    let mut client = FtpClient::connect(&params).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(
        entries.iter().any(|e| e.name == "中文文件.txt"),
        "{entries:?}"
    );
    let dst = local.join("dl.txt");
    client.download("/中文文件.txt", &dst).await.unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"gbk-content");
    let src = local.join("up.txt");
    std::fs::write(&src, "upload-gbk").unwrap();
    client.upload(&src, "/上传文件.txt").await.unwrap();
    assert_eq!(std::fs::read(root.join("上传文件.txt")).unwrap(), b"upload-gbk");
    client.mkdir("/中文目录").await.unwrap();
    assert!(root.join("中文目录").is_dir());
    client.rename("/上传文件.txt", "/改名.txt").await.unwrap();
    assert!(root.join("改名.txt").exists());
    assert_eq!(client.size_of("/改名.txt").await.unwrap(), 10);
    client.cwd("/中文目录").await.unwrap();
    client.cwd("/").await.unwrap();
    client.remove_file("/改名.txt").await.unwrap();
    client.remove_dir("/中文目录").await.unwrap();
    client.chmod("/中文文件.txt", 0o600).await.unwrap();
    client.quit().await.unwrap();
    server.stop();

    // 主动模式（suppaftp EPRT/PORT）+ EPSV 拒绝回退 PASV（raw GBK）
    let server = FtpMock::start(ftp_config(&root)).await;
    let mut params = ftp_params(&server);
    params.mode = FtpMode::Active;
    let mut client = FtpClient::connect(&params).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(entries.iter().any(|e| e.name == "中文文件.txt"));
    let dst = local.join("active.txt");
    client.download("/中文文件.txt", &dst).await.unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"gbk-content");
    client.quit().await.unwrap();
    server.stop();

    // raw 主动模式 + EPRT 拒绝回退 PORT
    let mut cfg = ftp_config(&root);
    cfg.gbk_names = true;
    cfg.reject_eprt = true;
    cfg.reject_epsv = true;
    let server = FtpMock::start(cfg).await;
    let mut params = ftp_params(&server);
    params.encoding = "gbk".into();
    params.mode = FtpMode::Active;
    let mut client = FtpClient::connect(&params).await.unwrap();
    let entries = client.list_entries(Some("/")).await.unwrap();
    assert!(!entries.is_empty());
    client.quit().await.unwrap();
    server.stop();

    // raw 被动 EPSV 拒绝回退 PASV
    let mut cfg = ftp_config(&root);
    cfg.gbk_names = true;
    cfg.reject_epsv = true;
    let server = FtpMock::start(cfg).await;
    let mut params = ftp_params(&server);
    params.encoding = "gbk".into();
    let mut client = FtpClient::connect(&params).await.unwrap();
    let dst = local.join("pasv.txt");
    client.download("/中文文件.txt", &dst).await.unwrap();
    client.quit().await.unwrap();
    server.stop();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}

#[tokio::test]
async fn ftp_via_proxies() {
    let root = temp_root("ftp-proxy");
    std::fs::write(root.join("p.txt"), "proxy").unwrap();
    let server = FtpMock::start(ftp_config(&root)).await;

    // SOCKS5 无认证
    let proxy_addr = start_socks5_proxy(None, false).await;
    let mut params = ftp_params(&server);
    params.proxy = Some(FtpProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: None,
        password: None,
    });
    let mut client = FtpClient::connect(&params).await.unwrap();
    assert!(client.list_entries(Some("/")).await.unwrap().iter().any(|e| e.name == "p.txt"));
    client.quit().await.unwrap();

    // SOCKS5 用户名密码（raw GBK 路径也走代理）
    let proxy_addr = start_socks5_proxy(Some(("pu".into(), "pp".into())), false).await;
    let mut params = ftp_params(&server);
    params.encoding = "gbk".into();
    params.proxy = Some(FtpProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: Some("pu".into()),
        password: Some("pp".into()),
    });
    let mut client = FtpClient::connect(&params).await.unwrap();
    assert!(client.list_entries(Some("/")).await.unwrap().iter().any(|e| e.name == "p.txt"));
    client.quit().await.unwrap();

    // SOCKS5 认证失败 / CONNECT 失败
    let mut bad = params.clone();
    bad.proxy.as_mut().unwrap().password = Some("wrong".into());
    assert!(FtpClient::connect(&bad).await.is_err());
    let proxy_addr = start_socks5_proxy(None, true).await;
    let mut params = ftp_params(&server);
    params.proxy = Some(FtpProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: None,
        password: None,
    });
    assert!(FtpClient::connect(&params).await.is_err());

    // HTTP CONNECT 无认证 / Basic 认证 / 失败
    let proxy_addr = start_http_proxy(None, false).await;
    let mut params = ftp_params(&server);
    params.proxy = Some(FtpProxy {
        kind: "http".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: None,
        password: None,
    });
    let mut client = FtpClient::connect(&params).await.unwrap();
    assert!(client.list_entries(Some("/")).await.unwrap().iter().any(|e| e.name == "p.txt"));
    client.quit().await.unwrap();

    // Basic base64("pu:pp") = cHU6cHA=
    let proxy_addr = start_http_proxy(Some("cHU6cHA=".into()), false).await;
    let mut params = ftp_params(&server);
    params.proxy = Some(FtpProxy {
        kind: "http".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: Some("pu".into()),
        password: Some("pp".into()),
    });
    let mut client = FtpClient::connect(&params).await.unwrap();
    client.quit().await.unwrap();

    let proxy_addr = start_http_proxy(None, true).await;
    let mut params = ftp_params(&server);
    params.proxy = Some(FtpProxy {
        kind: "http".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: None,
        password: None,
    });
    assert!(FtpClient::connect(&params).await.is_err());

    server.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ftps_explicit_and_implicit() {
    let root = temp_root("ftps");
    let local = temp_root("ftps-local");
    std::fs::write(root.join("s.txt"), "secure").unwrap();
    let ca_path = local.join("ca.pem");
    std::fs::write(&ca_path, FTPS_CERT_PEM).unwrap();

    // 显式 FTPS + CA 校验（tls_server_name=localhost）
    let mut cfg = ftp_config(&root);
    cfg.tls = Some(false);
    let server = FtpMock::start(cfg).await;
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Explicit;
    params.tls_server_name = Some("localhost".into());
    params.tls_ca_cert_path = Some(ca_path.to_string_lossy().into_owned());
    let mut client = FtpClient::connect(&params).await.unwrap();
    let dst = local.join("s.txt");
    client.download("/s.txt", &dst).await.unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"secure");
    let src = local.join("up.txt");
    std::fs::write(&src, "ftps-up").unwrap();
    client.upload(&src, "/up.txt").await.unwrap();
    assert_eq!(std::fs::read(root.join("up.txt")).unwrap(), b"ftps-up");
    client.quit().await.unwrap();

    // 显式 FTPS insecure skip
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Explicit;
    params.tls_insecure_skip_verify = true;
    let mut client = FtpClient::connect(&params).await.unwrap();
    assert!(client.list_entries(Some("/")).await.unwrap().iter().any(|e| e.name == "s.txt"));
    client.quit().await.unwrap();

    // 显式 FTPS 严格校验自签（无 CA）应失败
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Explicit;
    params.tls_server_name = Some("localhost".into());
    assert!(FtpClient::connect(&params).await.is_err());

    // CA 文件不存在 / 坏 PEM
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Explicit;
    params.tls_ca_cert_path = Some("/nonexistent/ca.pem".into());
    assert!(FtpClient::connect(&params).await.is_err());
    let bad_ca = local.join("bad.pem");
    std::fs::write(&bad_ca, "not a pem").unwrap();
    params.tls_ca_cert_path = Some(bad_ca.to_string_lossy().into_owned());
    assert!(FtpClient::connect(&params).await.is_err());
    server.stop();

    // 隐式 FTPS（raw）+ CA
    let mut cfg = ftp_config(&root);
    cfg.tls = Some(true);
    let server = FtpMock::start(cfg).await;
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Implicit;
    params.tls_server_name = Some("localhost".into());
    params.tls_ca_cert_path = Some(ca_path.to_string_lossy().into_owned());
    let mut client = FtpClient::connect(&params).await.unwrap();
    let dst = local.join("s2.txt");
    client.download("/s.txt", &dst).await.unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"secure");
    client.quit().await.unwrap();

    // 隐式 + 代理（raw 组合）
    let proxy_addr = start_socks5_proxy(None, false).await;
    let mut params = ftp_params(&server);
    params.tls_mode = FtpTlsMode::Implicit;
    params.tls_insecure_skip_verify = true;
    params.proxy = Some(FtpProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_addr.port(),
        username: None,
        password: None,
    });
    let mut client = FtpClient::connect(&params).await.unwrap();
    assert!(client.list_entries(Some("/")).await.unwrap().iter().any(|e| e.name == "s.txt"));
    client.quit().await.unwrap();
    server.stop();

    // 显式 FTPS + 非 UTF-8 编码组合报错
    let mut params = FtpParams {
        host: "127.0.0.1".into(),
        port: 21,
        username: "tester".into(),
        password: "secret".into(),
        tls_mode: FtpTlsMode::Explicit,
        encoding: "gbk".into(),
        ..Default::default()
    };
    assert!(FtpClient::connect(&params).await.is_err());
    params.encoding = "utf-8".into();
    params.port = 1;
    params.connect_timeout_secs = 2;
    assert!(FtpClient::connect(&params).await.is_err());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&local);
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "extra_coverage/scp.rs"]
mod scp;
#[allow(unused_imports)] use scp::*;
#[path = "extra_coverage/pure_local.rs"]
mod pure_local;
#[allow(unused_imports)] use pure_local::*;
