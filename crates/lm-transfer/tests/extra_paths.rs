//! lm-transfer 补充：本地文件操作边界（空目录/隐藏文件/符号链接/目录重命名）
//! 与 FTP mock 错误路径（登录失败 530、目录操作 550、LIST/CWD）。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lm_transfer::{
    create_local_dir, list_local_dir, remove_local, rename_local, FtpClient, FtpParams,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "lm-transfer-extra-{tag}-{}-{n}",
            std::process::id()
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
fn local_empty_dir_hidden_and_unicode() {
    let tmp = TempDir::new("empty");
    assert!(list_local_dir(&tmp.0).unwrap().is_empty());
    std::fs::write(tmp.0.join(".hidden"), b"x").unwrap();
    std::fs::write(tmp.0.join("中文 文件.txt"), b"hello").unwrap();
    let entries = list_local_dir(&tmp.0).unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&".hidden"), "{names:?}");
    assert!(names.contains(&"中文 文件.txt"), "{names:?}");
    let f = entries.iter().find(|e| e.name == "中文 文件.txt").unwrap();
    assert_eq!(f.size, 5);
}

#[test]
fn local_rename_dir_and_remove_nested_empty() {
    let tmp = TempDir::new("rename-dir");
    create_local_dir(&tmp.0.join("old")).unwrap();
    std::fs::write(tmp.0.join("old").join("a.txt"), b"x").unwrap();
    rename_local(&tmp.0.join("old"), &tmp.0.join("new")).unwrap();
    assert!(tmp.0.join("new").join("a.txt").is_file());
    assert!(!tmp.0.join("old").exists());
    // 重命名不存在的源报错；目标父目录不存在报错
    assert!(rename_local(&tmp.0.join("nope"), &tmp.0.join("x")).is_err());
    assert!(rename_local(&tmp.0.join("new"), &tmp.0.join("no-dir").join("x")).is_err());
    // 空路径参数
    assert!(rename_local(std::path::Path::new(""), &tmp.0.join("x")).is_err());
    assert!(create_local_dir(std::path::Path::new("")).is_err());
}

#[cfg(unix)]
#[test]
fn local_symlink_handling() {
    let tmp = TempDir::new("symlink");
    create_local_dir(&tmp.0.join("real-dir")).unwrap();
    std::fs::write(tmp.0.join("real-dir").join("inner.txt"), b"data").unwrap();
    std::os::unix::fs::symlink(tmp.0.join("real-dir"), tmp.0.join("link-dir")).unwrap();
    std::os::unix::fs::symlink(tmp.0.join("no-such-target"), tmp.0.join("broken")).unwrap();

    let entries = list_local_dir(&tmp.0).unwrap();
    let link = entries.iter().find(|e| e.name == "link-dir").unwrap();
    assert!(link.is_dir, "链接到目录应按目录展示以便浏览");
    let broken = entries.iter().find(|e| e.name == "broken").unwrap();
    assert!(!broken.is_dir);

    // 删符号链接只删链接，不动目标
    remove_local(&tmp.0.join("link-dir")).unwrap();
    assert!(tmp.0.join("real-dir").join("inner.txt").is_file());
    remove_local(&tmp.0.join("broken")).unwrap();
}

/// mock FTP：登录密码错误回 530。
#[tokio::test]
async fn ftp_login_failure_is_err() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (ctrl, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = tokio::io::split(ctrl);
        let mut lines = BufReader::new(read_half).lines();
        write_half.write_all(b"220 mock ftp\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            let cmd = line.split_whitespace().next().unwrap_or("").to_uppercase();
            match cmd.as_str() {
                "USER" => write_half.write_all(b"331 need pass\r\n").await.unwrap(),
                "PASS" => write_half.write_all(b"530 Login incorrect.\r\n").await.unwrap(),
                "QUIT" => {
                    write_half.write_all(b"221 bye\r\n").await.unwrap();
                    break;
                }
                _ => write_half.write_all(b"502 no\r\n").await.unwrap(),
            }
        }
    });
    let params = FtpParams {
        host: "127.0.0.1".into(),
        port: addr.port(),
        username: "user".into(),
        password: "wrong".into(),
        ..Default::default()
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        FtpClient::connect(&params),
    )
    .await
    .expect("登录失败不应挂起");
    assert!(result.is_err(), "530 应返回 Err");
    server.abort();
}

/// mock FTP：MKD/DELE/RMD 回 550 时错误透传；LIST/CWD 正常路径。
#[tokio::test]
async fn ftp_error_responses_and_list_cwd() {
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
                "CWD" => write_half.write_all(b"250 cwd ok\r\n").await.unwrap(),
                "MKD" | "DELE" | "RMD" => {
                    write_half
                        .write_all(b"550 Permission denied.\r\n")
                        .await
                        .unwrap()
                }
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
                    write_half.write_all(b"150 ok\r\n").await.unwrap();
                    let (mut data, _) = data_listener.take().unwrap().accept().await.unwrap();
                    data.write_all(
                        b"drwxr-xr-x 2 u g 4096 Dec 20 11:15 sub\r\n-rw-r--r-- 1 u g 3 Dec 20 11:15 a.txt\r\n",
                    )
                    .await
                    .unwrap();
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
        client.cwd("/sub").await.unwrap();
        let lines = client.list(None).await.unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("a.txt"));
        // 550 错误透传为 Err（不假装成功）
        assert!(client.mkdir("/denied").await.is_err());
        assert!(client.remove_file("/denied.txt").await.is_err());
        assert!(client.remove_dir("/denied-dir").await.is_err());
        // 参数校验在发命令前拦截
        assert!(client.mkdir("  ").await.is_err());
        assert!(client.rename("/a", " ").await.is_err());
        client.quit().await.unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), run)
        .await
        .expect("mock FTP 错误路径超时");
    tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .expect("mock FTP 服务器未退出")
        .unwrap();
    let cmds = commands.lock().unwrap().clone();
    assert!(cmds.iter().any(|c| c == "CWD /sub"), "{cmds:?}");
    assert!(cmds.iter().any(|c| c.starts_with("LIST")), "{cmds:?}");
}
