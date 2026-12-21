//! 传输面板联调：Altare 真 SSH，带进度回调的 SFTP 上传/下载往返 + 内容校验 + 清理
#[tokio::main]
async fn main() {
    let mut sp = lm_ssh::SshParams::new("sg-sgp06.altare.global", "root");
    sp.port = 25540;
    sp.private_key_path = Some(format!("{}/.ssh/id_ed25519", std::env::var("HOME").unwrap()));
    let conn = lm_ssh::SshConnection::connect(&sp).await.expect("SSH connect");
    println!("[PASS] SSH connect");
    let data = vec![b'x'; 300_000];
    let local_up = std::env::temp_dir().join("lm-transfer-up.bin");
    std::fs::write(&local_up, &data).unwrap();
    let mut events = 0;
    let n = conn.sftp_upload_with_progress(&local_up, "/root/lm-transfer-up.bin", |t, total| {
        events += 1; if events <= 3 || t == total { println!("  upload progress {t}/{total}"); }
    }).await.expect("upload");
    println!("[PASS] SFTP upload {n} 字节, 进度事件 {events} 次");
    let local_down = std::env::temp_dir().join("lm-transfer-down.bin");
    let mut events2 = 0;
    let n2 = conn.sftp_download_with_progress("/root/lm-transfer-up.bin", &local_down, |t, total| {
        events2 += 1; if events2 <= 3 || t == total { println!("  download progress {t}/{total}"); }
    }).await.expect("download");
    let back = std::fs::read(&local_down).unwrap();
    assert_eq!(back, data);
    println!("[PASS] SFTP download {n2} 字节, 进度事件 {events2} 次, 内容一致");
    conn.sftp_remove("/root/lm-transfer-up.bin").await.expect("cleanup");
    println!("[PASS] 清理远端文件");
    let _ = conn.disconnect().await;
}
