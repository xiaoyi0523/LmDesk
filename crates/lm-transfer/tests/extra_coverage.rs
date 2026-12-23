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

/// 跨平台建符号链接：Unix 直接 symlink；Windows 按目标类型选
/// symlink_dir / symlink_file（相对目标按链接父目录解析，断链按文件）。
fn symlink_any(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let target_abs = if target.is_absolute() {
            target.to_path_buf()
        } else {
            link.parent().map(|p| p.join(target)).unwrap_or_else(|| target.to_path_buf())
        };
        if target_abs.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target, link).unwrap();
        }
    }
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
    std::fs::write(&ca_path, FTPS_CA_PEM).unwrap();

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

// ---------- SCP（进程内 SSH mock，exec 真跑 sh/scp） ----------

fn ssh_params(server: &mock_ssh::MockSsh) -> lm_ssh::SshParams {
    let mut p = lm_ssh::SshParams::new("127.0.0.1", "tester");
    p.port = server.port();
    p.password = Some("secret".into());
    p.connect_timeout_secs = 10;
    p
}

fn ssh_config(root: &Path) -> mock_ssh::MockConfig {
    mock_ssh::MockConfig {
        root: root.to_path_buf(),
        password: Some("secret".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn scp_file_and_dir_via_sftp_and_exec() {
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

// ---------- 纯函数 / 本地往返 ----------

#[test]
fn ftp_params_and_list_parsing() {
    for (raw, want) in [
        ("", FtpMode::Auto), ("auto", FtpMode::Auto), ("自动", FtpMode::Auto),
        ("passive", FtpMode::Passive), ("pasv", FtpMode::Passive), ("被动", FtpMode::Passive),
        ("true", FtpMode::Passive), ("active", FtpMode::Active), ("port", FtpMode::Active),
        ("主动", FtpMode::Active), ("false", FtpMode::Active),
    ] {
        assert_eq!(FtpMode::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(FtpMode::parse("bogus").is_err());
    for (raw, want) in [
        ("", FtpTlsMode::None), ("none", FtpTlsMode::None), ("plain", FtpTlsMode::None),
        ("explicit", FtpTlsMode::Explicit), ("ftps", FtpTlsMode::Explicit),
        ("tls", FtpTlsMode::Explicit), ("implicit", FtpTlsMode::Implicit),
    ] {
        assert_eq!(FtpTlsMode::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(FtpTlsMode::parse("bogus").is_err());
    assert_eq!(FtpTlsMode::from_extra_value(None).unwrap(), FtpTlsMode::None);
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&serde_json::json!(true))).unwrap(),
        FtpTlsMode::Explicit
    );
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&serde_json::json!(false))).unwrap(),
        FtpTlsMode::None
    );
    assert!(FtpTlsMode::from_extra_value(Some(&serde_json::json!(42))).is_err());

    let base = || FtpParams {
        host: "127.0.0.1".into(),
        port: 21,
        username: "tester".into(),
        ..Default::default()
    };
    assert!(base().validate().is_ok());
    let mut p = base();
    p.host = "a b".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.port = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.username = "".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_server_name = Some(" ".into());
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_insecure_skip_verify = true;
    assert!(p.validate().is_err());
    let mut p = base();
    p.connect_timeout_secs = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.proxy = Some(FtpProxy { kind: "bogus".into(), host: "h".into(), port: 1, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.proxy = Some(FtpProxy { kind: "socks5".into(), host: "".into(), port: 0, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.mode = FtpMode::Active;
    p.proxy = Some(FtpProxy { kind: "http".into(), host: "h".into(), port: 8080, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.encoding = "bogus-encoding".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_mode = FtpTlsMode::Explicit;
    p.tls_insecure_skip_verify = true;
    p.tls_ca_cert_path = Some("/ca.pem".into());
    assert!(p.validate().is_err());

    // LIST 解析：Unix 文件/目录/链接/含空格、Windows、坏行
    let e = parse_list_line("-rw-r--r-- 1 alice staff 1234 Jan 01 2026 my file.txt").unwrap();
    assert_eq!(e.name, "my file.txt");
    assert_eq!(e.size, Some(1234));
    assert_eq!(e.owner.as_deref(), Some("alice"));
    assert_eq!(e.permissions, Some(0o644));
    let e = parse_list_line("drwxr-xr-x 2 alice staff 4096 Jan 01 2026 dir").unwrap();
    assert!(e.is_dir && e.size.is_none());
    let e = parse_list_line("lrwxrwxrwx 1 alice staff 7 Jan 01 2026 link -> target").unwrap();
    assert!(e.is_symlink && e.name == "link");
    let e = parse_list_line("01-01-26 11:15AM <DIR> My Dir").unwrap();
    assert!(e.is_dir && e.name == "My Dir");
    let e = parse_list_line("01-01-26 11:15PM 5678 file.txt").unwrap();
    assert_eq!(e.size, Some(5678));
    assert!(parse_list_line("").is_none());
    assert!(parse_list_line("total 12").is_none());
    assert!(parse_list_line("garbage line here").is_none());

    // MLSD 解析
    let e = parse_mlsd_line("type=file;size=42;modify=20260101120000;unix.mode=0644;unix.owner=bob; a.txt").unwrap();
    assert_eq!(e.size, Some(42));
    assert_eq!(e.permissions, Some(0o644));
    assert_eq!(e.owner.as_deref(), Some("bob"));
    assert!(e.mtime_unix.unwrap() > 0);
    let e = parse_mlsd_line("type=dir;size=4096; sub").unwrap();
    assert!(e.is_dir && e.size.is_none());
    let e = parse_mlsd_line("type=OS.unix=slink; link").unwrap();
    assert!(e.is_symlink);
    assert!(parse_mlsd_line("no facts here").is_none());
    assert_eq!(parse_mlsd_time("19700101000000"), Some(0));
    assert_eq!(parse_mlsd_time("20260101000000.123").unwrap(), 1767225600);
    assert!(parse_mlsd_time("short").is_none());
    assert!(parse_mlsd_time("abcdefghijklmn").is_none());

    // parse_dir_lines 互为回退 + parse_failed
    let lines = vec![
        "type=file;size=1; a.txt".to_string(),
        "-rw-r--r-- 1 u g 2 Jan 01 2026 b.txt".to_string(),
        "???".to_string(),
        "".to_string(),
    ];
    let entries = parse_dir_lines(&lines, true);
    assert_eq!(entries.len(), 3);
    assert!(entries[2].parse_failed);
    let entries = parse_dir_lines(&lines, false);
    assert_eq!(entries.len(), 3);
    assert_eq!(join_remote("/a/", "b"), "/a/b");
    assert_eq!(join_remote("", "b"), "/b");

    // 权限串特殊位
    assert_eq!(parse_unix_permissions("-rwsr-xr-x"), Some(0o4755));
    assert_eq!(parse_unix_permissions("drwxr-sr-t"), Some(0o2755 | 0o1000));
    assert_eq!(parse_unix_permissions("-rwSr--r--"), Some(0o4644));
    assert_eq!(parse_unix_permissions("drwxr-xr-T"), Some(0o1754));
    assert!(parse_unix_permissions("short").is_none());
    assert!(parse_unix_permissions("-rw?r--r--").is_none());
}

#[test]
fn local_fs_branches() {
    let root = temp_root("localfs");
    std::fs::write(root.join("b.txt"), "bb").unwrap();
    std::fs::write(root.join("A.txt"), "a").unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();
    std::fs::write(root.join("dir/c.txt"), "ccc").unwrap();
    symlink_any(root.join("b.txt"), root.join("link-file"));
    symlink_any(root.join("dir"), root.join("link-dir"));
    symlink_any(root.join("gone"), root.join("broken"));

    let entries = list_local_dir(&root).unwrap();
    assert!(entries[0].is_dir, "目录在前: {entries:?}");
    assert!(entries.iter().any(|e| e.name == "link-file" && !e.is_dir));
    assert!(entries.iter().any(|e| e.name == "broken"));
    assert!(list_local_dir(&root.join("nope")).is_err());

    create_local_dir(&root.join("newdir")).unwrap();
    assert!(root.join("newdir").is_dir());
    create_local_file(&root.join("new.txt")).unwrap();
    assert!(create_local_file(&root.join("new.txt")).is_err());

    rename_local(&root.join("new.txt"), &root.join("renamed.txt")).unwrap();
    assert!(rename_local(&root.join("renamed.txt"), &root.join("b.txt")).is_err());
    assert!(rename_local(&root.join("nope"), &root.join("x")).is_err());

    copy_local(&root.join("b.txt"), &root.join("b-copy.txt")).unwrap();
    assert_eq!(std::fs::read(root.join("b-copy.txt")).unwrap(), b"bb");
    copy_local(&root.join("dir"), &root.join("dir-copy")).unwrap();
    assert_eq!(std::fs::read(root.join("dir-copy/c.txt")).unwrap(), b"ccc");
    assert!(copy_local(&root.join("dir"), &root.join("dir/inner")).is_err());
    copy_local(&root.join("link-file"), &root.join("link-copy")).unwrap();
    // Unix/Windows 都重建链接；Windows 无建链权限时 copy_local 回退复制内容
    assert!(
        std::fs::symlink_metadata(root.join("link-copy")).unwrap().file_type().is_symlink()
            || std::fs::read(root.join("link-copy")).unwrap() == b"bb"
    );

    chmod_local(&root.join("b.txt"), 0o600, false).unwrap();
    chmod_local(&root.join("dir"), 0o750, true).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(root.join("b.txt")).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(root.join("dir/c.txt")).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    remove_local(&root.join("b-copy.txt")).unwrap();
    remove_local(&root.join("link-copy")).unwrap();
    assert!(root.join("b.txt").exists(), "删链接不删目标");
    assert!(remove_local(&root.join("dir")).is_err());
    assert!(remove_local(Path::new("/")).is_err());
    remove_local_recursive(&root.join("dir-copy")).unwrap();
    assert!(!root.join("dir-copy").exists());

    let archive = compress_local(&root.join("dir")).unwrap();
    assert!(archive.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn archive_branches() {
    for (raw, fmt) in [
        ("tar.gz", ArchiveFormat::TarGz), (".tgz", ArchiveFormat::TarGz),
        ("tar", ArchiveFormat::Tar), ("ZIP", ArchiveFormat::Zip),
        ("tar.bz2", ArchiveFormat::TarBz2), ("tbz2", ArchiveFormat::TarBz2),
        ("tar.xz", ArchiveFormat::TarXz), ("txz", ArchiveFormat::TarXz),
        ("gz", ArchiveFormat::Gz), ("gzip", ArchiveFormat::Gz),
        ("bz2", ArchiveFormat::Bz2), ("xz", ArchiveFormat::Xz),
    ] {
        assert_eq!(ArchiveFormat::parse(raw).unwrap(), fmt, "{raw}");
        assert_eq!(ArchiveFormat::parse(fmt.extension()).unwrap(), fmt);
    }
    assert!(ArchiveFormat::parse("7z").is_err());
    assert!(ArchiveFormat::Gz.is_single_file());
    assert!(!ArchiveFormat::Zip.is_single_file());
    assert!(ArchiveFormat::Zip.validate_level(Some(0)).is_ok());
    assert!(ArchiveFormat::Zip.validate_level(Some(10)).is_err());
    assert!(ArchiveFormat::Tar.validate_level(Some(99)).is_ok());
    assert!(ArchiveFormat::Gz.validate_level(Some(0)).is_err());
    assert!(ArchiveFormat::Gz.validate_level(None).is_ok());

    assert_eq!(archive_format_from_path("/a/b.tar.gz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.tgz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.zip"), Some(ArchiveFormat::Zip));
    assert_eq!(archive_format_from_path("/a/b.txt"), None);
    assert_eq!(shell_quote_remote("a'b"), "'a'\\''b'");

    // 远程命令构建
    assert!(build_remote_move_command("/a", "/b").unwrap().contains("mv"));
    assert!(build_remote_move_command("", "/b").is_err());
    for fmt in [
        ArchiveFormat::TarGz, ArchiveFormat::Tar, ArchiveFormat::Zip,
        ArchiveFormat::TarBz2, ArchiveFormat::TarXz, ArchiveFormat::Gz,
        ArchiveFormat::Bz2, ArchiveFormat::Xz,
    ] {
        // 单文件格式（gz/bz2/xz）传目录应报错，传文件才构建命令；
        // 打包格式传目录构建命令。
        if fmt.is_single_file() {
            assert!(
                build_remote_compress_command("/data/dir", fmt, Some(6), true).is_err(),
                "{fmt:?} 目录应报错"
            );
        }
        let cmd = build_remote_compress_command("/data/dir", fmt, Some(6), !fmt.is_single_file())
            .unwrap();
        assert!(!cmd.0.is_empty(), "{fmt:?}");
        let cmd = build_remote_decompress_command(&format!("/data/a.{}", fmt.extension()), Some("/out")).unwrap();
        assert!(!cmd.0.is_empty(), "{fmt:?}");
    }
    assert!(build_remote_decompress_command("/data/a.7z", None).is_err());
    assert!(build_remote_compress_command("/data/dir", ArchiveFormat::Gz, Some(0), false).is_err());

    // 本地压缩往返全格式
    let root = temp_root("archive");
    let tree = root.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("a.txt"), "hello archive").unwrap();
    std::fs::write(tree.join("sub/b.txt"), "nested").unwrap();
    for fmt in [
        ArchiveFormat::TarGz, ArchiveFormat::Tar, ArchiveFormat::Zip,
        ArchiveFormat::TarBz2, ArchiveFormat::TarXz,
    ] {
        let archive = compress_local_with_format(&tree, fmt, Some(6)).unwrap();
        assert!(archive.exists(), "{fmt:?}");
        let dest = root.join(format!("out-{}", fmt.extension()));
        std::fs::create_dir_all(&dest).unwrap();
        decompress_local(&archive, &dest).unwrap();
        let found = dest.join("tree/a.txt").exists() || dest.join("a.txt").exists();
        assert!(found, "{fmt:?} 解压结果: {:?}", std::fs::read_dir(&dest).unwrap().count());
        // 目标已存在报错
        assert!(compress_local_with_format(&tree, fmt, None).is_err());
    }
    for fmt in [ArchiveFormat::Gz, ArchiveFormat::Bz2, ArchiveFormat::Xz] {
        let file = root.join(format!("single-{}.txt", fmt.extension()));
        std::fs::write(&file, "single content").unwrap();
        let archive = compress_local_with_format(&file, fmt, None).unwrap();
        let dest = root.join(format!("single-out-{}", fmt.extension()));
        std::fs::create_dir_all(&dest).unwrap();
        let extracted = decompress_local(&archive, &dest).unwrap();
        assert_eq!(std::fs::read(&extracted).unwrap(), b"single content");
        // 单文件格式传目录报错
        assert!(compress_local_with_format(&tree, fmt, None).is_err());
    }
    // 坏归档解压报错
    let bad = root.join("bad.tar.gz");
    std::fs::write(&bad, "not an archive").unwrap();
    assert!(decompress_local(&bad, &root.join("bad-out")).is_err());
    assert!(decompress_local(&root.join("x.7z"), &root.join("o")).is_err());

    // multi：重名报错、取消、正常
    let a = root.join("m1.txt");
    let b = root.join("m2.txt");
    std::fs::write(&a, "1").unwrap();
    std::fs::write(&b, "2").unwrap();
    let archive = root.join("multi.zip");
    compress_local_multi(&[a.clone(), b.clone()], &archive, ArchiveFormat::Zip, None, None).unwrap();
    assert!(archive.exists());
    let dup_dir = root.join("dup");
    std::fs::create_dir_all(&dup_dir).unwrap();
    let a2 = dup_dir.join("m1.txt");
    std::fs::write(&a2, "x").unwrap();
    assert!(compress_local_multi(
        &[a.clone(), a2],
        &root.join("dup.zip"),
        ArchiveFormat::Zip,
        None,
        None
    )
    .is_err());
    let cancel = TransferCancel::new();
    cancel.cancel();
    assert!(compress_local_multi(
        &[a.clone()],
        &root.join("cancel.tar.gz"),
        ArchiveFormat::TarGz,
        None,
        Some(&cancel)
    )
    .is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn queue_state_machine_and_persistence() {
    let root = temp_root("queue");
    let mut q = TransferQueue::default();
    assert!(q.add(TransferDirection::Upload, PathBuf::from("/a"), " ".into(), None).is_err());
    let id = q
        .add(TransferDirection::Upload, PathBuf::from("/a"), "/r/a".into(), Some(100))
        .unwrap();
    let id2 = q
        .add(TransferDirection::Download, PathBuf::from("/b"), "/r/b".into(), None)
        .unwrap();
    assert_eq!(q.list().len(), 2);
    assert_eq!(q.next_pending().unwrap().id, id);
    assert_eq!(q.get(&id).unwrap().progress_percent(), Some(0.0));
    assert_eq!(q.get(&id2).unwrap().progress_percent(), None);
    assert!(q.get("nope").is_none());

    // 进度回调
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    q.set_progress_callback(std::sync::Arc::new(move |tid, done, total| {
        seen2.lock().unwrap().push((tid.to_string(), done, total));
    }));

    assert!(q.report_progress(&id, 10).is_err(), "pending 不能报进度");
    q.start(&id).unwrap();
    assert!(q.start(&id).is_err());
    assert!(q.remove(&id).is_err(), "running 不能删");
    q.report_progress(&id, 40).unwrap();
    q.report_progress(&id, 30).unwrap();
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 40, "单调不减");
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(q.get(&id).unwrap().progress_percent(), Some(40.0));

    q.pause(&id).unwrap();
    assert!(q.pause(&id).is_err());
    q.resume(&id).unwrap();
    q.start(&id).unwrap();
    q.complete(&id).unwrap();
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 100);
    assert!(q.complete(&id).is_err());
    assert!(q.fail(&id, "x").is_err());
    assert!(q.cancel(&id).is_err());

    q.start(&id2).unwrap();
    q.fail(&id2, "网络断开").unwrap();
    assert_eq!(q.get(&id2).unwrap().error.as_deref(), Some("网络断开"));
    q.retry(&id2).unwrap();
    assert_eq!(q.get(&id2).unwrap().status, TransferStatus::Pending);
    q.cancel(&id2).unwrap();
    assert!(q.resume(&id2).is_err());

    // upsert 替换与新增
    let mut task = q.get(&id).unwrap().clone();
    task.status = TransferStatus::Running;
    q.upsert(task);
    assert_eq!(q.get(&id).unwrap().status, TransferStatus::Running);
    let mut task = q.get(&id).unwrap().clone();
    task.id = "manual".into();
    task.status = TransferStatus::Verifying;
    q.upsert(task);
    assert_eq!(q.list().len(), 3);

    // 持久化：running/verifying 加载转 interrupted；损坏主文件回退 .bak
    let path = root.join("queue.json");
    q.save(&path).unwrap();
    q.save(&path).unwrap(); // 第二次保存使 .bak 也有同一份（.bak 存旧版，首次无旧版）
    let loaded = TransferQueue::load(&path);
    assert_eq!(loaded.get(&id).unwrap().status, TransferStatus::Interrupted);
    assert_eq!(loaded.get("manual").unwrap().status, TransferStatus::Interrupted);
    assert_eq!(loaded.get(&id2).unwrap().status, TransferStatus::Cancelled);
    std::fs::write(&path, "{broken").unwrap();
    let loaded = TransferQueue::load(&path);
    assert_eq!(loaded.list().len(), 3, "应回退 .bak");
    let loaded = TransferQueue::load(&root.join("missing.json"));
    assert!(loaded.list().is_empty());

    q.clear_finished();
    assert!(q.get(&id2).is_none());
    // id 经 upsert 处于 Running，运行中不能删（前面已断言）；先取消再删
    assert!(q.remove(&id).is_err());
    q.cancel(&id).unwrap();
    q.remove(&id).unwrap();
    assert!(q.remove(&id).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn sync_draft_log_branches() {
    let root = temp_root("sync");
    let src = root.join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbb").unwrap();
    symlink_any(src.join("a.txt"), src.join("link"));
    let entries = scan_local_dir(&src, true).unwrap();
    assert!(entries.iter().any(|e| e.rel_path == "a.txt" && !e.sha256.is_empty()));
    assert!(entries.iter().any(|e| e.rel_path == "sub" && e.is_dir));
    let entries = scan_local_dir(&src, false).unwrap();
    assert!(entries.iter().all(|e| e.sha256.is_empty()));
    assert!(scan_local_dir(&src.join("a.txt"), false).is_err());

    let entry = |rel: &str, size: u64, mtime: i64, hash: &str| FileEntryInfo {
        rel_path: rel.into(),
        size,
        mtime_secs: mtime,
        sha256: hash.into(),
        is_dir: false,
    };
    let source = vec![
        entry("new.txt", 1, 100, "h1"),
        entry("same.txt", 2, 100, "h2"),
        entry("newer.txt", 3, 200, "h3"),
        entry("older.txt", 4, 50, "h4"),
        entry("unknown.txt", 5, 100, ""),
    ];
    let target = vec![
        entry("same.txt", 2, 100, "h2"),
        entry("newer.txt", 9, 100, "hx"),
        entry("older.txt", 9, 100, "hy"),
        entry("unknown.txt", 5, 999, ""),
        entry("extra.txt", 6, 100, "h6"),
    ];
    let plan = build_sync_plan(&source, &target, "one_way", false).unwrap();
    let action = |rel: &str| plan.items.iter().find(|i| i.rel_path == rel).unwrap().action;
    assert_eq!(action("new.txt"), SyncAction::Add);
    assert_eq!(action("same.txt"), SyncAction::Skip);
    assert_eq!(action("newer.txt"), SyncAction::Overwrite);
    assert_eq!(action("older.txt"), SyncAction::Conflict);
    assert_eq!(action("unknown.txt"), SyncAction::Conflict);
    assert_eq!(action("extra.txt"), SyncAction::Delete);
    let plan = build_sync_plan(&source, &target, "one_way", true).unwrap();
    assert!(plan.first_sync_safe && !plan.notes.is_empty());
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "extra.txt").unwrap().action,
        SyncAction::Conflict
    );
    let plan = build_sync_plan(&source, &target, "two_way", false).unwrap();
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "extra.txt").unwrap().action,
        SyncAction::Add
    );
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "newer.txt").unwrap().action,
        SyncAction::Conflict
    );
    assert!(build_sync_plan(&source, &target, "bogus", false).is_err());

    assert_eq!(conflict_rename("a.txt", &[], "2026-12-23"), "a (冲突 2026-12-23).txt");
    assert_eq!(
        conflict_rename("dir/a.txt", &["dir/a (冲突 2026-12-23).txt".into()], "2026-12-23"),
        "dir/a (冲突 2026-12-23 2).txt"
    );
    assert_eq!(conflict_rename("README", &[], "2026-12-23"), "README (冲突 2026-12-23)");

    // 草稿
    let path = root.join("drafts.json");
    let mut store = DraftStore::load(&path).unwrap();
    store.autosave("k1", "/r/a.txt", "base", "v1");
    store.autosave("k1", "/r/a.txt", "", "v2");
    store.autosave("k1", "/r/a.txt", "", "v2");
    assert_eq!(store.get("k1").unwrap().versions.len(), 1);
    assert_eq!(store.get("k1").unwrap().base_sha256, "base");
    let restored = store.restore_version("k1", 0).unwrap();
    assert_eq!(restored.content, "v1");
    assert!(store.restore_version("nope", 0).is_err());
    assert!(store.restore_version("k1", 99).is_err());
    store.save(&path).unwrap();
    let loaded = DraftStore::load(&path).unwrap();
    assert_eq!(loaded.get("k1").unwrap().content, "v1");
    assert!(loaded.get("nope").is_none());
    std::fs::write(&path, "{bad").unwrap();
    assert!(DraftStore::load(&path).is_err());
    assert!(store.remove("k1"));
    assert!(!store.remove("k1"));
    assert!(remote_conflict("a", "b"));
    assert!(!remote_conflict("", "b"));
    assert!(!remote_conflict("a", "a"));

    // 日志分块与搜索
    let log = root.join("app.log");
    let text = "第一行 error\n".repeat(200);
    std::fs::write(&log, &text).unwrap();
    let chunk = read_log_chunk(&log, 0, 10).unwrap();
    assert!(!chunk.eof);
    assert!(chunk.next_offset > 0);
    let chunk = read_log_chunk(&log, chunk.next_offset, 1024 * 1024).unwrap();
    assert!(chunk.eof);
    let chunk = read_log_chunk(&log, u64::MAX / 2, 1024).unwrap();
    assert!(chunk.text.is_empty());
    assert!(read_log_chunk(&root.join("nope.log"), 0, 1024).is_err());
    let hits = search_in_file(&log, "error", 3).unwrap();
    assert_eq!(hits.len(), 3);
    assert!(search_in_file(&log, "不存在的词组xyz", 10).unwrap().is_empty());
    assert!(search_in_file(&log, "", 10).is_err());

    // 服务器间计划
    let plan = server_transfer_plan("A", "/a/f", "B", "root", "10.0.0.1", 0, "/b/f", true, false).unwrap();
    assert_eq!(plan.mode, "direct");
    assert!(plan.direct_command.contains("-P 22"));
    let plan = server_transfer_plan("A", "/a/f", "B", "root", "10.0.0.1", 2222, "/b/f", false, true).unwrap();
    assert_eq!(plan.mode, "relay");
    assert!(server_transfer_plan("A", "/a/f", "B", "root", "h", 22, "/b/f", false, false).is_err());
    assert!(server_transfer_plan("A", " ", "B", "root", "h", 22, "/b/f", true, false).is_err());
    let p = relay_temp_path(&root, "/srv/奇怪 name.txt");
    assert!(p.file_name().unwrap().to_string_lossy().contains("name.txt"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn resumable_and_durable_branches() {
    // SHA-256 已知向量 + 分块更新
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let mut h = Sha256::new();
    h.update(&vec![7u8; 100_000]);
    h.update(b"tail");
    let mut data = vec![7u8; 100_000];
    data.extend_from_slice(b"tail");
    assert_eq!(h.finalize_hex(), sha256_hex(&data));

    let root = temp_root("resumable");
    let src = root.join("src.bin");
    let data = vec![3u8; 300_000];
    std::fs::write(&src, &data).unwrap();
    assert_eq!(sha256_file(&src).unwrap(), sha256_hex(&data));
    assert!(sha256_file(&root.join("nope")).is_err());

    let identity = SourceIdentity::of_local_file(&src).unwrap();
    assert!(identity.matches(&identity));
    let mut other = identity.clone();
    other.mtime_secs = 0;
    assert!(identity.matches(&other));
    other.size += 1;
    assert!(!identity.matches(&other));
    assert!(SourceIdentity::of_local_file(&root).is_err());
    assert!(verify_scope_note(&identity).contains("SHA-256"));
    let mut size_only = identity.clone();
    size_only.sha256 = String::new();
    assert!(verify_scope_note(&size_only).contains("仅校验文件大小"));

    // 完整拷贝 + 限速器
    let target = root.join("out/dst.bin");
    let mut limiter = BandwidthLimiter::new(50_000_000);
    assert_eq!(limiter.bytes_per_sec(), 50_000_000);
    assert!(limiter.suggested_chunk_size(256 * 1024) > 0);
    let mut progress = Vec::new();
    let outcome = copy_resumable(
        &src,
        &target,
        Some(&mut limiter),
        &|| false,
        &|| false,
        &mut |done, total| progress.push((done, total)),
    )
    .unwrap();
    assert!(matches!(outcome, CopyOutcome::Done { bytes: 300_000, resumed_from: 0, .. }));
    assert_eq!(std::fs::read(&target).unwrap(), data);
    assert!(!progress.is_empty());

    // 暂停（首块后）-> 续传完成
    let target2 = root.join("dst2.bin");
    let calls = std::cell::Cell::new(0);
    let outcome = copy_resumable(
        &src,
        &target2,
        None,
        &|| {
            calls.set(calls.get() + 1);
            calls.get() > 1
        },
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(matches!(outcome, CopyOutcome::Paused { .. }), "{outcome:?}");
    let outcome = copy_resumable(&src, &target2, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
    assert!(matches!(outcome, CopyOutcome::Done { .. }));
    assert_eq!(std::fs::read(&target2).unwrap(), data);

    // 取消清理半成品
    let target3 = root.join("dst3.bin");
    let outcome = copy_resumable(&src, &target3, None, &|| false, &|| true, &mut |_, _| {}).unwrap();
    assert_eq!(outcome, CopyOutcome::Cancelled);
    assert!(!part_path(&target3).exists());

    // 源变化拒绝续传
    let target4 = root.join("dst4.bin");
    let manifest = ResumeManifest {
        source: SourceIdentity { size: 1, mtime_secs: 1, sha256: "x".into() },
        target_path: target4.to_string_lossy().into_owned(),
        confirmed_offset: 1,
        updated_at: 0,
    };
    manifest.save(&target4).unwrap();
    assert!(matches!(
        resume_decision(&target4, &identity),
        ResumeDecision::Rejected(_)
    ));
    assert!(copy_resumable(&src, &target4, None, &|| false, &|| false, &mut |_, _| {}).is_err());
    ResumeManifest::remove(&target4);
    assert!(ResumeManifest::load(&target4).is_none());
    assert_eq!(resume_decision(&target4, &identity), ResumeDecision::Fresh);

    // 半成品多写未确认字节 -> 截断续传；半成品缺失 -> Fresh
    let target5 = root.join("dst5.bin");
    std::fs::write(part_path(&target5), &data[..150_000]).unwrap();
    let manifest = ResumeManifest {
        source: identity.clone(),
        target_path: target5.to_string_lossy().into_owned(),
        confirmed_offset: 100_000,
        updated_at: 0,
    };
    manifest.save(&target5).unwrap();
    assert_eq!(resume_decision(&target5, &identity), ResumeDecision::ResumeFrom(100_000));
    assert_eq!(std::fs::metadata(part_path(&target5)).unwrap().len(), 100_000);
    std::fs::remove_file(part_path(&target5)).unwrap();
    assert_eq!(resume_decision(&target5, &identity), ResumeDecision::Fresh);
    ResumeManifest::remove(&target5);

    // verify_and_replace：大小不对/哈希不对/成功
    let part = root.join("v.part");
    let target6 = root.join("v.bin");
    std::fs::write(&target6, "old").unwrap();
    std::fs::write(&part, "short").unwrap();
    assert!(verify_and_replace(&part, &target6, &identity).is_err());
    std::fs::write(&part, vec![9u8; 300_000]).unwrap();
    assert!(verify_and_replace(&part, &target6, &identity).is_err());
    assert_eq!(std::fs::read(&target6).unwrap(), b"old");
    std::fs::write(&part, &data).unwrap();
    verify_and_replace(&part, &target6, &identity).unwrap();
    assert_eq!(std::fs::read(&target6).unwrap(), data);

    // 重试/并发/控制标签
    let policy = RetryPolicy::default();
    assert!(policy.delay_for(0).is_none());
    assert_eq!(policy.delay_for(1).unwrap().as_millis(), 1000);
    assert_eq!(policy.delay_for(3).unwrap().as_millis(), 4000);
    assert!(policy.delay_for(4).is_none());
    assert_eq!(check_concurrency(4).unwrap(), 4);
    assert!(check_concurrency(0).is_err());
    assert!(check_concurrency(17).is_err());
    assert!(TransferControl::Running.label().contains("进行中"));
    assert!(TransferControl::Paused.label().contains("暂停"));
    assert!(TransferControl::Cancelled.label().contains("取消"));

    // 限速器：不限速/首块立即/可中断
    let mut limiter = BandwidthLimiter::new(0);
    assert_eq!(limiter.throttle(1_000_000), std::time::Duration::ZERO);
    let mut limiter = BandwidthLimiter::new(1_000_000);
    assert_eq!(limiter.throttle(1000), std::time::Duration::ZERO);
    assert!(limiter.throttle_interruptible(1000, &|| true).is_none());
    let mut limiter = BandwidthLimiter::new(1_000_000_000);
    assert!(limiter.throttle_interruptible(10, &|| false).is_some());

    // canonical 路径别名
    std::fs::create_dir_all(root.join("x")).unwrap();
    let plain = canonical_target_key(&root.join("a.bin"));
    assert_eq!(plain, canonical_target_key(&root.join("./a.bin")));
    assert_eq!(plain, canonical_target_key(&root.join("x/../a.bin")));
    assert_ne!(plain, canonical_target_key(&root.join("b.bin")));
    let _ = std::fs::remove_dir_all(&root);
}
