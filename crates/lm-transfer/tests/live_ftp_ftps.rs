//! 真 FTP/FTPS 服务器联调（默认忽略，需显式开启）：
//!
//! ```sh
//! LM_FTP_LIVE_HOST=127.0.0.1 LM_FTP_LIVE_PORT=2121 \
//! LM_FTP_LIVE_USER=lmftp LM_FTP_LIVE_PASSWORD=... \
//! LM_FTP_LIVE_CA=/path/to/cert.pem LM_FTP_LIVE_SERVER_NAME=localhost \
//! cargo test -p lm-transfer --test live_ftp_ftps -- --ignored --nocapture
//! ```
//!
//! 覆盖：明文 FTP 登录/列表/上传/下载/删除；显式 FTPS（AUTH TLS）
//! 三种校验路径——自签 CA 严格校验（设 LM_FTP_LIVE_CA）、
//! 跳过校验、以及无 CA 严格校验必须失败（不降级明文）。

use std::sync::{Arc, Mutex};

use lm_transfer::{FtpClient, FtpParams, FtpTlsMode};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// 协议级防降级：服务器拒绝 AUTH TLS（502）时，显式 FTPS 连接必须
/// 直接失败，且绝不能继续发明文 USER/PASS。
#[tokio::test]
async fn ftps_auth_tls_rejected_never_sends_credentials() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let server = tokio::spawn(async move {
        let (ctrl, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = tokio::io::split(ctrl);
        let mut lines = BufReader::new(read_half).lines();
        write_half.write_all(b"220 mock ftp\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            seen2.lock().unwrap().push(line.clone());
            if line.to_uppercase().starts_with("AUTH") {
                write_half
                    .write_all(b"502 AUTH TLS not supported\r\n")
                    .await
                    .unwrap();
            } else {
                write_half.write_all(b"502 no\r\n").await.unwrap();
            }
        }
    });
    let params = FtpParams {
        host: "127.0.0.1".into(),
        port,
        username: "user".into(),
        password: "secret".into(),
        tls_mode: FtpTlsMode::Explicit,
        tls_insecure_skip_verify: true,
        ..Default::default()
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        FtpClient::connect(&params),
    )
    .await
    .expect("AUTH TLS 被拒不应挂起");
    assert!(result.is_err(), "AUTH TLS 502 应 Err");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let commands = seen.lock().unwrap().clone();
    assert!(
        commands.iter().any(|c| c.to_uppercase().starts_with("AUTH")),
        "应先发 AUTH TLS: {commands:?}"
    );
    assert!(
        !commands
            .iter()
            .any(|c| c.to_uppercase().starts_with("USER") || c.to_uppercase().starts_with("PASS")),
        "不得降级发明文凭证: {commands:?}"
    );
    server.abort();
}

fn live_params() -> Option<FtpParams> {
    Some(FtpParams {
        host: std::env::var("LM_FTP_LIVE_HOST").ok()?,
        port: std::env::var("LM_FTP_LIVE_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(21),
        username: std::env::var("LM_FTP_LIVE_USER").unwrap_or_else(|_| "anonymous".into()),
        password: std::env::var("LM_FTP_LIVE_PASSWORD").unwrap_or_default(),
        tls_server_name: std::env::var("LM_FTP_LIVE_SERVER_NAME").ok(),
        ..Default::default()
    })
}

async fn exercise(client: &mut FtpClient, tag: &str) {
    let lines = client.list(None).await.expect("list");
    println!("[{tag}] list {} lines", lines.len());
    let dir = format!("lmdesk-live-{tag}-{}", std::process::id());
    client.mkdir(&dir).await.expect("mkdir");
    let local = std::env::temp_dir().join(format!("lmdesk-live-{tag}.bin"));
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&local, &payload).unwrap();
    let remote = format!("{dir}/payload.bin");
    let up = client.upload(&local, &remote).await.expect("upload");
    assert_eq!(up, payload.len() as u64);
    let back = std::env::temp_dir().join(format!("lmdesk-live-{tag}-back.bin"));
    let down = client.download(&remote, &back).await.expect("download");
    assert_eq!(down, payload.len() as u64);
    assert_eq!(std::fs::read(&back).unwrap(), payload, "往返内容一致");
    client.remove_file(&remote).await.expect("remove_file");
    client.remove_dir(&dir).await.expect("remove_dir");
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_file(&back);
}

#[tokio::test]
#[ignore = "需要真 FTP 服务器：设 LM_FTP_LIVE_HOST 后 --ignored 运行"]
async fn live_plain_ftp() {
    let params = live_params().expect("未设 LM_FTP_LIVE_HOST");
    let mut client = FtpClient::connect(&params).await.expect("plain connect");
    exercise(&mut client, "plain").await;
    client.quit().await.expect("quit");
}

#[tokio::test]
#[ignore = "需要真 FTPS 服务器：设 LM_FTP_LIVE_HOST 后 --ignored 运行"]
async fn live_ftps_explicit_insecure_and_strict() {
    let base = live_params().expect("未设 LM_FTP_LIVE_HOST");

    // 无 CA 严格校验：自签证书必须被拒（且不降级明文登录成功）
    let mut strict = base.clone();
    strict.tls_mode = FtpTlsMode::Explicit;
    if std::env::var("LM_FTP_LIVE_CA").is_err() {
        let r = FtpClient::connect(&strict).await;
        assert!(r.is_err(), "自签证书无 CA 时严格校验应失败");
        println!("[ftps-strict] 自签无 CA 正确拒绝: {:?}", r.err());
    }

    // 跳过校验：显式 opt-in 后可连
    let mut insecure = base.clone();
    insecure.tls_mode = FtpTlsMode::Explicit;
    insecure.tls_insecure_skip_verify = true;
    let mut client = FtpClient::connect(&insecure)
        .await
        .expect("ftps insecure connect");
    exercise(&mut client, "ftps-insecure").await;
    client.quit().await.expect("quit");

    // CA 严格校验：把服务器自签证书作 CA 信任
    if let Ok(ca) = std::env::var("LM_FTP_LIVE_CA") {
        let mut with_ca = base.clone();
        with_ca.tls_mode = FtpTlsMode::Explicit;
        with_ca.tls_ca_cert_path = Some(ca);
        let mut client = FtpClient::connect(&with_ca)
            .await
            .expect("ftps CA connect");
        exercise(&mut client, "ftps-ca").await;
        client.quit().await.expect("quit");
    }
}
