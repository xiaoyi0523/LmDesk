use super::*;
use std::sync::Mutex;

#[test]
fn queue_state_machine() {
    let mut q = TransferQueue::new();
    let seen: Arc<Mutex<Vec<(u64, Option<u64>)>>> = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    q.set_progress_callback(Arc::new(move |_id, done, total| {
        seen2.lock().unwrap().push((done, total));
    }));
    let id = q
        .add(
            TransferDirection::Upload,
            PathBuf::from("/tmp/a.bin"),
            "/remote/a.bin".into(),
            Some(100),
        )
        .unwrap();
    assert_eq!(q.next_pending().unwrap().id, id);
    assert!(q.complete(&id).is_err(), "pending 不能直接完成");
    q.start(&id).unwrap();
    assert!(q.start(&id).is_err(), "不能重复启动");
    assert!(q.remove(&id).is_err(), "running 不能删除");
    q.report_progress(&id, 40).unwrap();
    q.report_progress(&id, 30).unwrap(); // 单调不减
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 40);
    assert_eq!(q.get(&id).unwrap().progress_percent(), Some(40.0));
    q.complete(&id).unwrap();
    assert_eq!(q.get(&id).unwrap().status, TransferStatus::Done);
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 100);
    assert!(q.fail(&id, "x").is_err());
    assert_eq!(seen.lock().unwrap().len(), 2);

    let id2 = q
        .add(TransferDirection::Download, PathBuf::from("/tmp/b"), "/r/b".into(), None)
        .unwrap();
    q.start(&id2).unwrap();
    q.fail(&id2, "连接断开").unwrap();
    assert_eq!(q.get(&id2).unwrap().error.as_deref(), Some("连接断开"));
    q.retry(&id2).unwrap();
    assert_eq!(q.get(&id2).unwrap().status, TransferStatus::Pending);
    q.remove(&id2).unwrap();
    assert!(q.get(&id2).is_none());
    q.clear_finished();
    assert!(q.list().is_empty());
    assert!(q.add(TransferDirection::Upload, PathBuf::from("/tmp/x"), " ".into(), None).is_err());
}

#[test]
fn ftp_tls_mode_from_extra_and_validate() {
    use serde_json::json;
    assert_eq!(FtpTlsMode::from_extra_value(None).unwrap(), FtpTlsMode::None);
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&json!(false))).unwrap(),
        FtpTlsMode::None
    );
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&json!(true))).unwrap(),
        FtpTlsMode::Explicit
    );
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&json!("explicit"))).unwrap(),
        FtpTlsMode::Explicit
    );
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&json!("FTPS"))).unwrap(),
        FtpTlsMode::Explicit
    );
    // 拼写错误不能静默降级明文
    assert!(FtpTlsMode::from_extra_value(Some(&json!("explict"))).is_err());
    assert!(FtpTlsMode::from_extra_value(Some(&json!(123))).is_err());

    let base = FtpParams {
        host: "ftp.example.com".into(),
        username: "u".into(),
        ..Default::default()
    };
    assert!(base.validate().is_ok());
    // 明文 + TLS 选项矛盾
    let mut p = base.clone();
    p.tls_insecure_skip_verify = true;
    assert!(p.validate().is_err());
    // 跳过校验与 CA 不能同时
    let mut p = base.clone();
    p.tls_mode = FtpTlsMode::Explicit;
    p.tls_insecure_skip_verify = true;
    p.tls_ca_cert_path = Some("/tmp/ca.pem".into());
    assert!(p.validate().is_err());
    // 显式 TLS + CA 合法，SNI 缺省用 host
    let mut p = base.clone();
    p.tls_mode = FtpTlsMode::Explicit;
    p.tls_ca_cert_path = Some("/tmp/ca.pem".into());
    assert!(p.validate().is_ok());
    assert_eq!(p.tls_domain(), "ftp.example.com");
    p.tls_server_name = Some("localhost".into());
    assert_eq!(p.tls_domain(), "localhost");
    // 旧连接 JSON（无 tls 字段）默认明文
    let old: FtpParams =
        serde_json::from_str(r#"{"host":"h","username":"u"}"#).unwrap();
    assert_eq!(old.tls_mode, FtpTlsMode::None);
    assert_eq!(old.port, 21);
}

#[test]
fn parse_pem_certificates_roundtrip_and_errors() {
    // "hello" 的 base64，验证解码与多块拼接（非真证书，仅测 PEM 解析）
    let pem = "-----BEGIN CERTIFICATE-----\naGVsbG8=\n-----END CERTIFICATE-----\n\
               -----BEGIN CERTIFICATE-----\nd29ybGQ=\n-----END CERTIFICATE-----\n";
    let certs = parse_pem_certificates(pem).unwrap();
    assert_eq!(certs.len(), 2);
    assert_eq!(certs[0].as_ref(), b"hello");
    assert_eq!(certs[1].as_ref(), b"world");
    assert!(parse_pem_certificates("no cert here").is_err());
    assert!(parse_pem_certificates(
        "-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----"
    )
    .is_err());
    assert!(parse_pem_certificates("-----BEGIN CERTIFICATE-----\naGVsbG8=").is_err());
}

#[tokio::test]
async fn ftp_connect_refused_is_err() {
    let params = FtpParams {
        host: "127.0.0.1".into(),
        port: 1,
        username: "anonymous".into(),
        password: String::new(),
    ..Default::default()
    };
    assert!(FtpClient::connect(&params).await.is_err());
}

/// 临时目录守卫：drop 时清理，断言失败也不残留。
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "lm-transfer-test-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

    #[test]
fn local_copy_create_chmod_compress_recursive_remove() {
    let dir = TempDir::new("ops");
    let root = &dir.0;
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    std::fs::write(root.join("src/a.txt"), b"hello").unwrap();
    std::fs::write(root.join("src/sub/b.txt"), b"world").unwrap();
    copy_local(&root.join("src"), &root.join("dst")).unwrap();
    assert_eq!(std::fs::read(root.join("dst/sub/b.txt")).unwrap(), b"world");
    assert!(copy_local(&root.join("src"), &root.join("dst")).is_err(), "目标存在不覆盖");
    assert!(copy_local(&root.join("src"), &root.join("src/inner")).is_err(), "不能复制进自身");
    create_local_file(&root.join("new.txt")).unwrap();
    assert!(create_local_file(&root.join("new.txt")).is_err());
    chmod_local(&root.join("dst"), 0o750, true).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.join("dst/a.txt")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
    }
    assert!(chmod_local(&root.join("dst"), 0o10000, false).is_err());
    let tar = compress_local(&root.join("src")).unwrap();
    assert!(tar.is_file() && tar.to_string_lossy().ends_with("src.tar.gz"));
    assert!(compress_local(&root.join("src")).is_err(), "压缩包存在不覆盖");
    remove_local_recursive(&root.join("dst")).unwrap();
    assert!(!root.join("dst").exists());
    assert!(remove_local_recursive(Path::new("/")).is_err());
}

#[test]
fn local_dir_list_create_remove_rename() {
    let tmp = TempDir::new("local");
    let root = &tmp.0;
    std::fs::write(root.join("b.txt"), b"hello").unwrap();
    std::fs::write(root.join("A.txt"), b"hi").unwrap();
    create_local_dir(&root.join("sub")).unwrap();
    std::fs::write(root.join("sub").join("inner.txt"), b"x").unwrap();

    let entries = list_local_dir(root).unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["sub", "A.txt", "b.txt"], "目录在前、其余按名排序");
    let sub = &entries[0];
    assert!(sub.is_dir && sub.size == 0 && sub.path == root.join("sub"));
    let b = entries.iter().find(|e| e.name == "b.txt").unwrap();
    assert!(!b.is_dir && b.size == 5 && b.modified.is_some());
    // LocalEntry 可序列化（前端展示用）。
    fn assert_serialize<T: Serialize>(_: &T) {}
    assert_serialize(b);
    assert!(list_local_dir(&root.join("b.txt")).is_err(), "文件不是目录");
    assert!(list_local_dir(&root.join("nope")).is_err(), "不存在应 Err");
    assert!(list_local_dir(Path::new("")).is_err());

    // create_local_dir：单级、已存在/父目录不存在都报错。
    assert!(create_local_dir(&root.join("sub")).is_err(), "已存在应 Err");
    assert!(create_local_dir(&root.join("nope").join("child")).is_err());

    // rename_local：正常改名、不覆盖已存在目标、同名无操作。
    rename_local(&root.join("b.txt"), &root.join("c.txt")).unwrap();
    assert!(root.join("c.txt").is_file() && !root.join("b.txt").exists());
    assert!(
        rename_local(&root.join("c.txt"), &root.join("A.txt")).is_err(),
        "目标已存在不覆盖"
    );
    assert!(root.join("A.txt").is_file());
    rename_local(&root.join("c.txt"), &root.join("c.txt")).unwrap();
    assert!(rename_local(&root.join("nope"), &root.join("nope")).is_err());

    // remove_local：文件、空目录可删；非空目录拒绝（不递归）。
    assert!(remove_local(&root.join("sub")).is_err(), "非空目录应 Err");
    remove_local(&root.join("sub").join("inner.txt")).unwrap();
    remove_local(&root.join("sub")).unwrap();
    remove_local(&root.join("c.txt")).unwrap();
    assert!(remove_local(&root.join("c.txt")).is_err(), "已删再删应 Err");
    assert!(remove_local(Path::new("/")).is_err(), "拒绝删根目录");
    assert!(remove_local(Path::new(".")).is_err(), "拒绝删 .");
}

#[tokio::test]
async fn copy_with_progress_chunks_and_unknown_total() {
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let mut reader = std::io::Cursor::new(data.clone());
    let mut writer: Vec<u8> = Vec::new();
    let mut seen: Vec<(u64, u64)> = Vec::new();
    let n = copy_with_progress(&mut reader, &mut writer, data.len() as u64, &mut |t, total| {
        seen.push((t, total))
    })
    .await
    .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(writer, data);
    assert_eq!(seen.first(), Some(&(0, 150_000)));
    assert_eq!(seen.last(), Some(&(150_000, 150_000)));
    assert_eq!(seen.len(), 4, "起始回调 + 3 块（64KiB/块）");
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "单调递增");

    // 总大小未知传 0；空输入只回调一次 (0, 0)。
    let mut empty = std::io::Cursor::new(Vec::new());
    let mut sink: Vec<u8> = Vec::new();
    let mut seen = Vec::new();
    let n = copy_with_progress(&mut empty, &mut sink, 0, &mut |t, total| seen.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(seen, [(0, 0)]);
}

/// 本地 mock FTP 服务器（PASV/STOR/RETR/SIZE）真跑上传/下载进度回调。
#[tokio::test]
async fn ftp_upload_download_with_progress_mock_server() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    let tmp = TempDir::new("ftp");
    let upload_payload: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let download_payload: Vec<u8> = (0..70_000u32).map(|i| (i % 241) as u8).collect();
    let local_up = tmp.0.join("up.bin");
    std::fs::write(&local_up, &upload_payload).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let uploaded: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let uploaded2 = uploaded.clone();
    let download2 = download_payload.clone();
    let server = tokio::spawn(async move {
        let (ctrl, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = tokio::io::split(ctrl);
        let mut lines = BufReader::new(read_half).lines();
        write_half.write_all(b"220 mock ftp\r\n").await.unwrap();
        let mut data_listener: Option<TcpListener> = None;
        while let Ok(Some(line)) = lines.next_line().await {
            let cmd = line.split_whitespace().next().unwrap_or("").to_uppercase();
            match cmd.as_str() {
                "USER" => write_half.write_all(b"331 need pass\r\n").await.unwrap(),
                "PASS" => write_half.write_all(b"230 ok\r\n").await.unwrap(),
                "TYPE" => write_half.write_all(b"200 ok\r\n").await.unwrap(),
                "SIZE" => {
                    let uploaded_len = uploaded2.lock().unwrap().len();
                    if line.contains("up.bin") && uploaded_len > 0 {
                        let msg = format!("213 {uploaded_len}\r\n");
                        write_half.write_all(msg.as_bytes()).await.unwrap();
                    } else if line.contains(".part") {
                        write_half.write_all(b"550 no part\r\n").await.unwrap();
                    } else {
                        let msg = format!("213 {}\r\n", download2.len());
                        write_half.write_all(msg.as_bytes()).await.unwrap();
                    }
                }
                "RNFR" => write_half.write_all(b"350 ready\r\n").await.unwrap(),
                "RNTO" => write_half.write_all(b"250 renamed\r\n").await.unwrap(),
                "DELE" => write_half.write_all(b"250 removed\r\n").await.unwrap(),
                "REST" => write_half.write_all(b"350 restart ok\r\n").await.unwrap(),
                "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let p = l.local_addr().unwrap().port();
                    let msg = format!(
                        "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                        p / 256,
                        p % 256
                    );
                    data_listener = Some(l);
                    write_half.write_all(msg.as_bytes()).await.unwrap();
                }
                "STOR" => {
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    let mut buf = Vec::new();
                    data.read_to_end(&mut buf).await.unwrap();
                    *uploaded2.lock().unwrap() = buf;
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "RETR" => {
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    data.write_all(&download2).await.unwrap();
                    data.shutdown().await.unwrap();
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "QUIT" => {
                    write_half.write_all(b"221 bye\r\n").await.unwrap();
                    break;
                }
                _ => write_half.write_all(b"502 no\r\n").await.unwrap(),
            }
        }
    });

    let run = async {
        let params = FtpParams {
            host: "127.0.0.1".into(),
            port: addr.port(),
            username: "anonymous".into(),
            password: String::new(),
        ..Default::default()
        };
        let mut client = FtpClient::connect(&params).await.unwrap();

        let mut up_seen: Vec<(u64, u64)> = Vec::new();
        let n = client
            .upload_with_progress(&local_up, "/up.bin", |t, total| up_seen.push((t, total)))
            .await
            .unwrap();
        assert_eq!(n, upload_payload.len() as u64);
        assert_eq!(up_seen.first(), Some(&(0, 150_000)));
        assert_eq!(up_seen.last(), Some(&(150_000, 150_000)));
        assert!(up_seen.windows(2).all(|w| w[0].0 < w[1].0));

        let local_down = tmp.0.join("nested").join("down.bin");
        let mut down_seen: Vec<(u64, u64)> = Vec::new();
        let n = client
            .download_with_progress("/down.bin", &local_down, |t, total| {
                down_seen.push((t, total))
            })
            .await
            .unwrap();
        assert_eq!(n, download_payload.len() as u64);
        assert_eq!(down_seen.first(), Some(&(0, 70_000)), "SIZE 探得 total");
        assert_eq!(down_seen.last(), Some(&(70_000, 70_000)));
        assert_eq!(std::fs::read(&local_down).unwrap(), download_payload);

        client.quit().await.unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), run)
        .await
        .expect("mock FTP 传输超时");
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .expect("mock FTP 服务器未退出")
        .unwrap();
    assert_eq!(*uploaded.lock().unwrap(), upload_payload);
}

#[test]
fn parse_list_lines() {
    let e = parse_list_line("drwxr-xr-x 2 user group 4096 Dec 20 11:15 my dir").unwrap();
    assert_eq!((e.name.as_str(), e.is_dir, e.size), ("my dir", true, None));
    let e = parse_list_line("-rw-r--r-- 1 user group 123 Jan  1  2026 a.txt").unwrap();
    assert_eq!((e.name.as_str(), e.is_dir, e.size), ("a.txt", false, Some(123)));
    // 符号链接按文件删，名字取 -> 左侧
    let e = parse_list_line("lrwxrwxrwx 1 user group 4 Dec 20 11:15 link -> /etc").unwrap();
    assert_eq!((e.name.as_str(), e.is_dir, e.size), ("link", false, Some(4)));
    let e = parse_list_line("12-20-26  11:15AM       <DIR>          sub dir").unwrap();
    assert_eq!((e.name.as_str(), e.is_dir, e.size), ("sub dir", true, None));
    let e = parse_list_line("12-20-26  11:15AM              1234 file.txt").unwrap();
    assert_eq!((e.name.as_str(), e.is_dir, e.size), ("file.txt", false, Some(1234)));
    assert!(parse_list_line("total 8").is_none());
    assert!(parse_list_line("").is_none());
    assert_eq!(join_remote("/a/b/", "c.txt"), "/a/b/c.txt");
    assert_eq!(join_remote("/", "c.txt"), "/c.txt");
}

/// 本地 mock FTP 服务器真跑 MKD/RNFR/RNTO/DELE/RMD 与递归删除的 LIST 遍历。
#[tokio::test]
async fn ftp_dir_ops_mock_server() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let commands: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let commands2 = commands.clone();
    let server = tokio::spawn(async move {
        let (ctrl, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = tokio::io::split(ctrl);
        let mut lines = BufReader::new(read_half).lines();
        write_half.write_all(b"220 mock ftp\r\n").await.unwrap();
        let mut data_listener: Option<TcpListener> = None;
        while let Ok(Some(line)) = lines.next_line().await {
            commands2.lock().unwrap().push(line.clone());
            let cmd = line.split_whitespace().next().unwrap_or("").to_uppercase();
            match cmd.as_str() {
                "USER" => write_half.write_all(b"331 need pass\r\n").await.unwrap(),
                "PASS" => write_half.write_all(b"230 ok\r\n").await.unwrap(),
                "MKD" => write_half.write_all(b"257 created\r\n").await.unwrap(),
                "RNFR" => write_half.write_all(b"350 ready\r\n").await.unwrap(),
                "RNTO" => write_half.write_all(b"250 renamed\r\n").await.unwrap(),
                "DELE" | "RMD" => write_half.write_all(b"250 removed\r\n").await.unwrap(),
                "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let p = l.local_addr().unwrap().port();
                    let msg = format!(
                        "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                        p / 256,
                        p % 256
                    );
                    data_listener = Some(l);
                    write_half.write_all(msg.as_bytes()).await.unwrap();
                }
                "LIST" => {
                    let path = line.split_whitespace().nth(1).unwrap_or("");
                    let body = match path {
                        "/tree" => "drwxr-xr-x 2 u g 4096 Dec 20 11:15 sub\r\n-rw-r--r-- 1 u g 3 Dec 20 11:15 a.txt\r\n",
                        "/tree/sub" => "-rw-r--r-- 1 u g 3 Dec 20 11:15 b.txt\r\n",
                        _ => "",
                    };
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    data.write_all(body.as_bytes()).await.unwrap();
                    data.shutdown().await.unwrap();
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "QUIT" => {
                    write_half.write_all(b"221 bye\r\n").await.unwrap();
                    break;
                }
                _ => write_half.write_all(b"502 no\r\n").await.unwrap(),
            }
        }
    });

    let run = async {
        let params = FtpParams {
            host: "127.0.0.1".into(),
            port: addr.port(),
            username: "anonymous".into(),
            password: String::new(),
        ..Default::default()
        };
        let mut client = FtpClient::connect(&params).await.unwrap();
        client.mkdir("/newdir").await.unwrap();
        client.rename("/old.txt", "/new.txt").await.unwrap();
        assert!(client.rename("/a", "/a").await.is_err(), "同名重命名应本地报错");
        assert!(client.mkdir("").await.is_err());
        client.remove("/file.txt", false, false).await.unwrap();
        client.remove("/emptydir", true, false).await.unwrap();
        assert!(client.remove("/", true, true).await.is_err(), "拒绝删根目录");
        client.remove("/tree", true, true).await.unwrap();
        client.quit().await.unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), run)
        .await
        .expect("mock FTP 目录操作超时");
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .expect("mock FTP 服务器未退出")
        .unwrap();
    let cmds = commands.lock().unwrap().clone();
    for expect in [
        "MKD /newdir",
        "RNFR /old.txt",
        "RNTO /new.txt",
        "DELE /file.txt",
        "RMD /emptydir",
        // 递归删除顺序：子目录内容 -> 子目录 -> 文件 -> 根目录
        "DELE /tree/sub/b.txt",
        "RMD /tree/sub",
        "DELE /tree/a.txt",
        "RMD /tree",
    ] {
        assert!(cmds.iter().any(|c| c == expect), "缺少命令 {expect}，实际 {cmds:?}");
    }
    let pos = |c: &str| cmds.iter().position(|x| x == c).unwrap();
    assert!(pos("DELE /tree/sub/b.txt") < pos("RMD /tree/sub"));
    assert!(pos("RMD /tree/sub") < pos("RMD /tree"));
}

#[test]
fn shell_quote_escapes() {
    assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
}

#[test]
fn archive_format_parse_and_remote_commands() {
    assert_eq!(ArchiveFormat::parse("tgz").unwrap(), ArchiveFormat::TarGz);
    assert_eq!(ArchiveFormat::parse(".ZIP").unwrap(), ArchiveFormat::Zip);
    assert_eq!(ArchiveFormat::parse("tar.xz").unwrap(), ArchiveFormat::TarXz);
    assert!(ArchiveFormat::parse("rar").is_err());
    assert!(ArchiveFormat::TarGz.validate_level(Some(0)).is_err());
    assert!(ArchiveFormat::Zip.validate_level(Some(0)).is_ok());
    assert!(ArchiveFormat::Zip.validate_level(Some(10)).is_err());
    assert_eq!(archive_format_from_path("/a/b.tar.gz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.tgz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.zip"), Some(ArchiveFormat::Zip));
    assert_eq!(archive_format_from_path("/a/b.gz"), Some(ArchiveFormat::Gz));
    assert_eq!(archive_format_from_path("/a/b.txt"), None);

    let (cmd, dest) = build_remote_compress_command("/srv/my dir", ArchiveFormat::Zip, Some(9), true).unwrap();
    assert_eq!(dest, "/srv/my dir.zip");
    assert!(cmd.starts_with("cd '/srv' && if command -v zip"), "{cmd}");
    assert!(cmd.contains("zip -r -q -9 'my dir.zip' 'my dir'"), "{cmd}");
    assert!(cmd.contains("python3 - 'my dir.zip' 'my dir' '9'"), "{cmd}");
    let (cmd, dest) = build_remote_compress_command("/srv/a", ArchiveFormat::TarGz, Some(1), true).unwrap();
    assert_eq!(dest, "/srv/a.tar.gz");
    assert!(cmd.starts_with("GZIP=-1 tar -czf '/srv/a.tar.gz' -C '/srv' 'a'"), "{cmd}");
    assert!(build_remote_compress_command("/srv/a", ArchiveFormat::Gz, None, true).is_err(), "gz 不能压目录");
    assert!(build_remote_compress_command("/srv/a", ArchiveFormat::TarGz, Some(99), true).is_err());

    let (cmd, dest) = build_remote_decompress_command("/srv/a.tar.gz", None).unwrap();
    assert_eq!(dest, "/srv");
    assert_eq!(cmd, "mkdir -p '/srv' && tar --no-same-owner -xzf '/srv/a.tar.gz' -C '/srv'");
    let (cmd, dest) = build_remote_decompress_command("/srv/a.zip", Some("/opt/out")).unwrap();
    assert_eq!(dest, "/opt/out");
    assert!(cmd.contains("unzip -o -q '/srv/a.zip' -d '/opt/out'"), "{cmd}");
    assert!(cmd.contains("python3 -m zipfile -e '/srv/a.zip' '/opt/out'"), "{cmd}");
    let (cmd, dest) = build_remote_decompress_command("/srv/a.log.gz", None).unwrap();
    assert_eq!(dest, "/srv/a.log");
    assert_eq!(cmd, "gzip -dc '/srv/a.log.gz' > '/srv/a.log'");
    let (_, dest) = build_remote_decompress_command("/srv/a.log.xz", Some("/opt")).unwrap();
    assert_eq!(dest, "/opt/a.log");
    assert!(build_remote_decompress_command("/srv/a.rar", None).is_err());

    assert_eq!(
        build_remote_move_command("/a b", "/c").unwrap(),
        "mv -- '/a b' '/c'"
    );
    assert!(build_remote_move_command("/a", "/a").is_err());
}

#[test]
fn local_compress_formats_roundtrip() {
    let dir = TempDir::new("archive");
    let root = &dir.0;
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    std::fs::write(root.join("src/a.txt"), b"hello archive").unwrap();
    std::fs::write(root.join("src/sub/b.txt"), b"nested").unwrap();
    for fmt in [ArchiveFormat::TarGz, ArchiveFormat::Zip, ArchiveFormat::Tar, ArchiveFormat::TarXz, ArchiveFormat::TarBz2] {
        let archive = compress_local_with_format(&root.join("src"), fmt, Some(6)).unwrap();
        assert!(archive.is_file(), "{archive:?}");
        let out = root.join(format!("out-{}", fmt.extension().replace('.', "-")));
        let dest = decompress_local(&archive, &out).unwrap();
        assert_eq!(dest, out);
        assert_eq!(std::fs::read(out.join("src/a.txt")).unwrap(), b"hello archive");
        assert_eq!(std::fs::read(out.join("src/sub/b.txt")).unwrap(), b"nested");
    }
    // 单文件 gz 往返
    let gz = compress_local_with_format(&root.join("src/a.txt"), ArchiveFormat::Gz, Some(9)).unwrap();
    let out = root.join("out-gz");
    let file = decompress_local(&gz, &out).unwrap();
    assert_eq!(file, out.join("a.txt"));
    assert_eq!(std::fs::read(&file).unwrap(), b"hello archive");
    assert!(compress_local_with_format(&root.join("src"), ArchiveFormat::Gz, None).is_err());
    assert!(decompress_local(&root.join("src/a.txt"), &root.join("out-x")).is_err());
}
/// 本地 mock FTP：目录递归上传/下载（总进度）+ 上传取消删半成品。
#[tokio::test]
async fn ftp_dir_transfer_and_cancel_mock_server() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    let tmp = TempDir::new("ftp-dir");
    let src = tmp.0.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), b"hello").unwrap();
    std::fs::write(src.join("sub/b.txt"), b"world!").unwrap();
    let big = tmp.0.join("big.bin");
    std::fs::write(&big, vec![3u8; 200_000]).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let commands: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let commands2 = commands.clone();
    let stored: Arc<Mutex<std::collections::HashMap<String, Vec<u8>>>> =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let stored2 = stored.clone();
    let server = tokio::spawn(async move {
        let (ctrl, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = tokio::io::split(ctrl);
        let mut lines = BufReader::new(read_half).lines();
        write_half.write_all(b"220 mock ftp\r\n").await.unwrap();
        let mut data_listener: Option<TcpListener> = None;
        let mut rnfr: Option<String> = None;
        let mut rest_offset: usize = 0;
        while let Ok(Some(line)) = lines.next_line().await {
            commands2.lock().unwrap().push(line.clone());
            let mut parts = line.splitn(2, ' ');
            let cmd = parts.next().unwrap_or("").to_uppercase();
            let arg = parts.next().unwrap_or("").trim().to_string();
            match cmd.as_str() {
                "USER" => write_half.write_all(b"331 need pass\r\n").await.unwrap(),
                "PASS" => write_half.write_all(b"230 ok\r\n").await.unwrap(),
                "TYPE" => write_half.write_all(b"200 ok\r\n").await.unwrap(),
                "MKD" => write_half.write_all(b"257 created\r\n").await.unwrap(),
                "DELE" => write_half.write_all(b"250 removed\r\n").await.unwrap(),
                "SIZE" => {
                    let size = stored2.lock().unwrap().get(&arg).map(|v| v.len());
                    match size {
                        Some(n) => write_half
                            .write_all(format!("213 {n}\r\n").as_bytes()).await.unwrap(),
                        None => write_half.write_all(b"550 not found\r\n").await.unwrap(),
                    }
                }
                "RNFR" => {
                    rnfr = Some(arg.clone());
                    write_half.write_all(b"350 ready\r\n").await.unwrap()
                }
                "RNTO" => {
                    if let Some(from) = rnfr.take() {
                        let body = stored2.lock().unwrap().remove(&from);
                        if let Some(body) = body {
                            stored2.lock().unwrap().insert(arg.clone(), body);
                        }
                    }
                    write_half.write_all(b"250 renamed\r\n").await.unwrap()
                }
                "REST" => {
                    rest_offset = arg.parse().unwrap_or(0);
                    write_half.write_all(b"350 restart ok\r\n").await.unwrap()
                }
                "APPE" => {
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    let mut buf = Vec::new();
                    data.read_to_end(&mut buf).await.unwrap();
                    stored2.lock().unwrap().entry(arg.clone()).or_default().extend(buf);
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let p = l.local_addr().unwrap().port();
                    write_half
                        .write_all(
                            format!("227 Entering Passive Mode (127,0,0,1,{},{})\r\n", p / 256, p % 256)
                                .as_bytes(),
                        )
                        .await
                        .unwrap();
                    data_listener = Some(l);
                }
                "STOR" => {
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    let mut buf = Vec::new();
                    data.read_to_end(&mut buf).await.unwrap();
                    stored2.lock().unwrap().insert(arg.clone(), buf);
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "RETR" => {
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    let body = stored2.lock().unwrap().get(&arg).cloned().unwrap_or_default();
                    let start = rest_offset.min(body.len());
                    rest_offset = 0;
                    data.write_all(&body[start..]).await.unwrap();
                    data.shutdown().await.unwrap();
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "LIST" => {
                    // 按已存文件拼 LIST：/up 有 sub 目录 + a.txt，/up/sub 有 b.txt
                    let body = match arg.as_str() {
                        "/up" => "drwxr-xr-x 2 u g 4096 Dec 20 11:15 sub\r\n-rw-r--r-- 1 u g 5 Dec 20 11:15 a.txt\r\n",
                        "/up/sub" => "-rw-r--r-- 1 u g 6 Dec 20 11:15 b.txt\r\n",
                        _ => "",
                    };
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    data.write_all(body.as_bytes()).await.unwrap();
                    data.shutdown().await.unwrap();
                    write_half.write_all(b"226 done\r\n").await.unwrap();
                }
                "QUIT" => {
                    write_half.write_all(b"221 bye\r\n").await.unwrap();
                    break;
                }
                _ => write_half.write_all(b"502 no\r\n").await.unwrap(),
            }
        }
    });

    let run = async {
        let params = FtpParams {
            host: "127.0.0.1".into(),
            port: addr.port(),
            username: "anonymous".into(),
            password: String::new(),
        ..Default::default()
        };
        let mut client = FtpClient::connect(&params).await.unwrap();
        // 目录上传：总进度 11 字节
        let mut seen = Vec::new();
        let stats = client
            .upload_dir_cancellable(&src, "/up", None, |t, total| seen.push((t, total)))
            .await
            .unwrap();
        assert_eq!((stats.files, stats.bytes), (2, 11));
        assert_eq!(seen.first(), Some(&(0, 11)));
        assert_eq!(seen.last(), Some(&(11, 11)));
        // 目录下载回本地
        let down = tmp.0.join("down");
        let stats = client
            .download_dir_cancellable("/up", &down, None, |_, _| {})
            .await
            .unwrap();
        assert_eq!((stats.files, stats.bytes), (2, 11));
        assert_eq!(std::fs::read(down.join("a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(down.join("sub/b.txt")).unwrap(), b"world!");
        // 上传取消并明确删半成品：第一块后置位，应删远端 .part
        let cancel = TransferCancel::new();
        let c2 = cancel.clone();
        let err = client
            .upload_cancellable(&big, "/big.bin", Some(cancel), |t, _| {
                if t > 0 {
                    c2.cancel_deleting_part();
                }
            })
            .await
            .unwrap_err();
        assert!(matches!(err, TransferError::Cancelled), "{err}");
        client.quit().await.unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), run)
        .await
        .expect("mock FTP 目录传输超时");
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .expect("mock FTP 服务器未退出")
        .unwrap();
    let cmds = commands.lock().unwrap().clone();
    for expect in ["MKD /up", "MKD /up/sub", "STOR /up/a.txt.part", "STOR /up/sub/b.txt.part", "RNTO /up/a.txt", "DELE /big.bin.part"] {
        assert!(cmds.iter().any(|c| c == expect), "缺少 {expect}，实际 {cmds:?}");
    }
    assert_eq!(stored.lock().unwrap().get("/up/a.txt").unwrap(), b"hello");
}

#[test]
fn transfer_queue_persistence_running_becomes_interrupted() {
    let dir = std::env::temp_dir().join(format!("lm-transfer-queue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("transfers.json");
    let mut q = TransferQueue::new();
    q.upsert(TransferTask {
        id: "t1".into(),
        direction: TransferDirection::Download,
        local_path: dir.join("a.bin"),
        remote_path: "/a.bin".into(),
        status: TransferStatus::Running,
        total_bytes: Some(1000),
        transferred_bytes: 400,
        error: None,
        protocol: "sftp".into(),
        asset_id: "a1".into(),
        asset_name: "srv".into(),
        part_path: dir.join("a.bin.part").to_string_lossy().into_owned(),
        rate_bps: 1024,
        created_unix: 1,
        updated_unix: 2,
        target_fingerprint: "tf1-abc".into(),
        target_label: "ssh srv:22".into(),
        attempt: 1,
        state_version: 3,
    });
    q.save(&path).unwrap();
    let loaded = TransferQueue::load(&path);
    let tasks = loaded.list();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, TransferStatus::Interrupted);
    assert_eq!(tasks[0].transferred_bytes, 400);
    assert_eq!(tasks[0].rate_bps, 1024);
    assert_eq!(tasks[0].target_fingerprint, "tf1-abc");
    assert_eq!(tasks[0].attempt, 1);
    assert_eq!(tasks[0].state_version, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mlsd_parse_and_parse_failed_keeps_raw() {
    let e = parse_mlsd_line(
        "type=file;size=123;modify=20261220111500;unix.mode=0644;unix.owner=deploy; my file.txt",
    ).unwrap();
    assert_eq!(e.name, "my file.txt");
    assert_eq!(e.size, Some(123));
    assert_eq!(e.permissions, Some(0o644));
    assert_eq!(e.owner.as_deref(), Some("deploy"));
    assert!(e.mtime_unix.is_some());
    let rows = parse_dir_lines(&["??? weird line".to_string()], false);
    assert!(rows[0].parse_failed);
    assert_eq!(rows[0].raw.as_deref(), Some("??? weird line"));
}

#[test]
fn transfer_queue_load_falls_back_to_backup_when_main_corrupt() {
    let dir = std::env::temp_dir().join(format!("lm-transfer-queue-bak-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("transfers.json");
    let mut q = TransferQueue::new();
    let id = q
        .add(TransferDirection::Download, dir.join("a.bin"), "/a.bin".into(), Some(10))
        .unwrap();
    q.save(&path).unwrap();
    q.save(&path).unwrap(); // 第二次保存使 .bak 也有同一份
    // 模拟断电半截写损坏主文件：应回退 .bak 而不是丢整个队列
    std::fs::write(&path, "[{\"id\":").unwrap();
    let loaded = TransferQueue::load(&path);
    assert_eq!(loaded.list().len(), 1);
    assert_eq!(loaded.list()[0].id, id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transfer_queue_concurrent_alias_saves_stay_parseable() {
    // 两个队列实例经别名路径（x/../）并发保存同一文件：
    // 双层锁串行化，最终文件必为某一份完整 JSON。
    let dir = std::env::temp_dir().join(format!("lm-transfer-queue-alias-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("x")).unwrap();
    let p1 = dir.join("transfers.json");
    let p2 = dir.join("x/../transfers.json");
    let make = |dir: &Path, name: &str| {
        let mut q = TransferQueue::new();
        q.add(
            TransferDirection::Upload,
            dir.join(name),
            format!("/{name}"),
            Some(1),
        )
        .unwrap();
        q
    };
    let q1 = make(&dir, "a.bin");
    let q2 = make(&dir, "b.bin");
    let h1 = std::thread::spawn(move || {
        for _ in 0..20 {
            q1.save(&p1).unwrap();
        }
    });
    let h2 = std::thread::spawn(move || {
        for _ in 0..20 {
            q2.save(&p2).unwrap();
        }
    });
    h1.join().unwrap();
    h2.join().unwrap();
    let loaded = TransferQueue::load(&dir.join("transfers.json"));
    assert_eq!(loaded.list().len(), 1);
    assert!(["/a.bin", "/b.bin"].contains(&loaded.list()[0].remote_path.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn queue_clear_finished_keeps_paused_and_interrupted() {
    // FILE-03：清理已完成只清 done/failed/cancelled，
    // paused/interrupted/pending/running/verifying 必须保留（可续传）。
    let mut q = TransferQueue::new();
    let mk = |id: &str, status: TransferStatus| TransferTask {
        id: id.into(),
        direction: TransferDirection::Download,
        local_path: PathBuf::from("/tmp/a.bin"),
        remote_path: "/srv/a.bin".into(),
        status,
        total_bytes: Some(100),
        transferred_bytes: 40,
        error: None,
        protocol: "sftp".into(),
        asset_id: "asset-1".into(),
        asset_name: "srv".into(),
        part_path: "/tmp/a.bin.part".into(),
        rate_bps: 0,
        created_unix: 1,
        updated_unix: 2,
        target_fingerprint: String::new(),
        target_label: String::new(),
        attempt: 0,
        state_version: 0,
    };
    for (id, status) in [
        ("done", TransferStatus::Done),
        ("failed", TransferStatus::Failed),
        ("cancelled", TransferStatus::Cancelled),
        ("paused", TransferStatus::Paused),
        ("interrupted", TransferStatus::Interrupted),
        ("pending", TransferStatus::Pending),
        ("running", TransferStatus::Running),
        ("verifying", TransferStatus::Verifying),
    ] {
        q.upsert(mk(id, status));
    }
    q.clear_finished();
    let kept: Vec<&str> = q.list().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(kept, ["paused", "interrupted", "pending", "running", "verifying"]);
}

#[test]
fn queue_upsert_rejects_stale_state_version() {
    // R08：晚到的 running 进度写（旧版本）不能覆盖 done 终局。
    let mut q = TransferQueue::new();
    let mk = |status: TransferStatus, version: u64| TransferTask {
        id: "t1".into(),
        direction: TransferDirection::Download,
        local_path: PathBuf::from("/tmp/a.bin"),
        remote_path: "/srv/a.bin".into(),
        status,
        total_bytes: Some(100),
        transferred_bytes: 40,
        error: None,
        protocol: "sftp".into(),
        asset_id: "asset-1".into(),
        asset_name: "srv".into(),
        part_path: String::new(),
        rate_bps: 0,
        created_unix: 1,
        updated_unix: 2,
        target_fingerprint: String::new(),
        target_label: String::new(),
        attempt: 0,
        state_version: version,
    };
    q.upsert(mk(TransferStatus::Done, 5));
    q.upsert(mk(TransferStatus::Running, 4));
    assert_eq!(q.get("t1").unwrap().status, TransferStatus::Done);
    q.upsert(mk(TransferStatus::Paused, 6));
    assert_eq!(q.get("t1").unwrap().status, TransferStatus::Paused);
}
