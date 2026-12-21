//! 后端补齐真验：Altare 真 SSH（sg-sgp06.altare.global:25540，root，
//! ~/.ssh/id_ed25519）。覆盖目录递归传、取消清理、递归删除、
//! 远程 move/compress(多格式+级别)/decompress、SCP 文件/目录/取消。
//! 运行：cargo run -p lm-transfer --example transfer_backend_live
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lm_ssh::{SshConnection, SshParams, TransferCancel};
use lm_transfer::{
    build_remote_compress_command, build_remote_decompress_command, build_remote_move_command,
    ArchiveFormat, ScpClient,
};

async fn exec_ok(conn: &SshConnection, cmd: &str) -> String {
    let out = conn.exec_command(cmd).await.expect("exec");
    assert_eq!(
        out.exit_code,
        Some(0),
        "命令失败 {cmd}: {}{}",
        out.stderr,
        out.stdout
    );
    out.stdout
}

#[tokio::main]
async fn main() {
    let home = std::env::var("HOME").unwrap();
    let mut sp = SshParams::new("sg-sgp06.altare.global", "root");
    sp.port = 25540;
    sp.private_key_path = Some(format!("{home}/.ssh/id_ed25519"));
    let conn = Arc::new(SshConnection::connect(&sp).await.expect("SSH connect"));
    println!("[PASS] SSH connect Altare");
    let tools = exec_ok(&conn, "for t in tar zip unzip gzip bzip2 xz scp; do command -v $t || echo MISSING:$t; done").await;
    println!("远端工具:\n{tools}");

    let pid = std::process::id();
    let base = format!("/tmp/lm-backend-{pid}");
    let local_root = std::env::temp_dir().join(format!("lm-backend-{pid}"));
    let _ = std::fs::remove_dir_all(&local_root);
    let src = local_root.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    std::fs::write(src.join("a.txt"), b"hello lmdesk").unwrap();
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(src.join("sub/b.bin"), &big).unwrap();
    exec_ok(&conn, &format!("mkdir -p {base}")).await;

    // 1) SFTP 目录递归上传（总进度）
    let mut events = Vec::new();
    let stats = conn
        .sftp_upload_dir_cancellable(&src, &format!("{base}/tree"), None, |t, total| {
            events.push((t, total))
        })
        .await
        .expect("sftp_upload_dir");
    assert_eq!(stats.files, 2);
    assert_eq!(stats.bytes, 12 + 300_000);
    assert_eq!(events.first(), Some(&(0, 300_012)));
    assert_eq!(events.last(), Some(&(300_012, 300_012)));
    assert!(events.windows(2).all(|w| w[0].0 <= w[1].0));
    println!("[PASS] sftp_upload_dir stats={stats:?} 进度事件 {} 次", events.len());

    // 2) SFTP 目录递归下载
    let down = local_root.join("down");
    let stats = conn
        .sftp_download_dir_cancellable(&format!("{base}/tree"), &down, None, |_, _| {})
        .await
        .expect("sftp_download_dir");
    assert_eq!(stats.files, 2);
    assert_eq!(std::fs::read(down.join("a.txt")).unwrap(), b"hello lmdesk");
    assert_eq!(std::fs::read(down.join("sub/b.bin")).unwrap(), big);
    assert!(down.join("empty").is_dir());
    println!("[PASS] sftp_download_dir stats={stats:?} 内容一致");

    // 3) 远程 move / compress 多格式+级别 / decompress
    let cmd = build_remote_move_command(&format!("{base}/tree/a.txt"), &format!("{base}/moved.txt")).unwrap();
    exec_ok(&conn, &cmd).await;
    assert_eq!(exec_ok(&conn, &format!("cat {base}/moved.txt")).await, "hello lmdesk");
    println!("[PASS] remote move");
    for (fmt, level) in [
        (ArchiveFormat::TarGz, Some(1)),
        (ArchiveFormat::Zip, Some(9)),
        (ArchiveFormat::Tar, None),
        (ArchiveFormat::TarBz2, Some(6)),
        (ArchiveFormat::TarXz, Some(6)),
    ] {
        let (cmd, archive) =
            build_remote_compress_command(&format!("{base}/tree"), fmt, level, true).unwrap();
        let out = conn.exec_command(&cmd).await.unwrap();
        if out.exit_code != Some(0) {
            // 远程缺对应工具（如 Altare 无 bzip2）时真实报错即为预期行为。
            println!("[SKIP] remote {} 远程缺工具真实报错: {}", fmt.extension(), out.stderr.trim());
            continue;
        }
        let out_dir = format!("{base}/out-{}", fmt.extension().replace('.', "-"));
        let (cmd, dest) = build_remote_decompress_command(&archive, Some(&out_dir)).unwrap();
        exec_ok(&conn, &cmd).await;
        assert_eq!(dest, out_dir);
        let content = exec_ok(&conn, &format!("wc -c < {out_dir}/tree/sub/b.bin")).await;
        assert_eq!(content.trim(), "300000", "{} 解压内容", fmt.extension());
        println!("[PASS] remote compress/decompress {} level={level:?} -> {archive}", fmt.extension());
    }
    // 单文件 gz
    let (cmd, archive) =
        build_remote_compress_command(&format!("{base}/moved.txt"), ArchiveFormat::Gz, Some(9), false).unwrap();
    exec_ok(&conn, &cmd).await;
    let (cmd, dest) = build_remote_decompress_command(&archive, Some(&format!("{base}/gzout"))).unwrap();
    exec_ok(&conn, &cmd).await;
    assert_eq!(exec_ok(&conn, &format!("cat {dest}")).await, "hello lmdesk");
    println!("[PASS] remote gz compress/decompress -> {dest}");

    // 4) 取消：单文件上传/下载/目录上传，半成品清理
    let big_local = local_root.join("big.bin");
    std::fs::write(&big_local, vec![9u8; 5_000_000]).unwrap();
    let cancel = TransferCancel::new();
    let c2 = cancel.clone();
    let err = conn
        .sftp_upload_cancellable(&big_local, &format!("{base}/big.bin"), Some(cancel), |t, _| {
            if t > 0 {
                c2.cancel();
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(err, lm_ssh::SshError::Cancelled), "{err}");
    let exists = conn
        .exec_command(&format!("test -e {base}/big.bin"))
        .await
        .unwrap()
        .exit_code;
    assert_ne!(exists, Some(0), "取消后远端半成品应已删除");
    println!("[PASS] sftp_upload 取消 + 远端半成品清理");

    // 先完整上传再取消下载
    conn.sftp_upload(&big_local, &format!("{base}/big.bin")).await.unwrap();
    let cancel = TransferCancel::new();
    let c2 = cancel.clone();
    let local_down = local_root.join("big-down.bin");
    let err = conn
        .sftp_download_cancellable(&format!("{base}/big.bin"), &local_down, Some(cancel), |t, _| {
            if t > 0 {
                c2.cancel();
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(err, lm_ssh::SshError::Cancelled), "{err}");
    assert!(!local_down.exists(), "取消后本地半成品应已删除");
    println!("[PASS] sftp_download 取消 + 本地半成品清理");

    // 5) SCP 文件/目录/取消
    let scp = ScpClient::from_arc_connection(conn.clone());
    let r = scp
        .upload_cancellable(&src.join("a.txt"), &format!("{base}/scp-a.txt"), None, |_, _| {})
        .await
        .expect("scp upload file");
    assert_eq!((r.bytes, r.files), (12, 1));
    let scp_down = local_root.join("scp-a-down.txt");
    let r = scp
        .download_cancellable(&format!("{base}/scp-a.txt"), &scp_down, false, None, |_, _| {})
        .await
        .expect("scp download file");
    assert_eq!(std::fs::read(&scp_down).unwrap(), b"hello lmdesk");
    println!("[PASS] scp 文件往返 {r:?}");

    let r = scp
        .upload_cancellable(&src, &base, None, |_, _| {})
        .await
        .expect("scp upload dir");
    assert_eq!(r.files, 2);
    let scp_dir_down = local_root.join("scp-down");
    let r = scp
        .download_cancellable(&format!("{base}/tree"), &scp_dir_down, true, None, |_, _| {})
        .await
        .expect("scp download dir");
    assert_eq!(r.files, 2);
    assert_eq!(
        std::fs::read(scp_dir_down.join("tree/sub/b.bin")).unwrap(),
        big
    );
    println!("[PASS] scp 目录递归往返 {r:?}");

    let cancel = TransferCancel::new();
    let c2 = cancel.clone();
    let err = scp
        .upload_cancellable(&big_local, &format!("{base}/scp-big.bin"), Some(cancel), |t, _| {
            if t > 0 {
                c2.cancel();
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(err, lm_transfer::TransferError::Cancelled), "{err}");
    let exists = conn
        .exec_command(&format!("test -e {base}/scp-big.bin"))
        .await
        .unwrap()
        .exit_code;
    assert_ne!(exists, Some(0), "SCP 取消后远端半成品应已删除");
    println!("[PASS] scp 上传取消 + 半成品清理");

    // 6) sftp_remove 目录递归 + 守卫
    assert!(conn.sftp_remove("/").await.is_err());
    conn.sftp_remove(&base).await.expect("sftp_remove recursive");
    let exists = conn
        .exec_command(&format!("test -e {base}"))
        .await
        .unwrap()
        .exit_code;
    assert_ne!(exists, Some(0));
    println!("[PASS] sftp_remove 目录递归删除整棵树");
    let _ = std::fs::remove_dir_all(&local_root);
    let _ = conn.disconnect().await;
    println!("[PASS] 全部真验完成，远端/本地临时文件已清理");
    let _ = Path::new("");
    let _: PathBuf = PathBuf::new();
}
