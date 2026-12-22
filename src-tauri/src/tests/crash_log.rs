//! 崩溃日志单测：脱敏、落盘、轮转、读/导出/清空与路径防穿越。
use super::*;
use crate::crash_log;

#[test]
fn redact_masks_secrets_everywhere() {
    let cases = [
        ("password=hunter2 连接失败", "hunter2"),
        ("\"api_key\": \"abc123xyz\"", "abc123xyz"),
        ("Authorization: Bearer abcdefgh12345678", "abcdefgh12345678"),
        ("mysql://root:s3cret@db.example.com:3306/app", "s3cret"),
        ("token: ghp_1234567890abcdefghij", "ghp_1234567890"),
        ("key sk-1234567890abcdefghijklmnop", "sk-1234567890"),
        ("TAURI_SIGNING_PRIVATE_KEY=base64blobvalue", "base64blobvalue"),
        (
            "-----BEGIN PRIVATE KEY-----\nMIIBsecret\n-----END PRIVATE KEY-----",
            "MIIBsecret",
        ),
    ];
    for (input, secret) in cases {
        let out = crash_log::redact(input);
        assert!(!out.contains(secret), "未脱敏: {input} -> {out}");
        assert!(out.contains("已脱敏") || out.contains("<redacted>") || out.contains("[凭据]") || out.contains("***"), "应有脱敏标记: {out}");
    }
    // 普通文本不误伤
    let plain = "连接 db.example.com:3306 超时，版本 0.1.0";
    assert_eq!(crash_log::redact(plain), plain);
}

#[test]
fn write_list_read_export_clear_roundtrip() {
    let dir = super::temp_dir("crash-log");
    let logs = dir.join("logs");
    let name = crash_log::write_log_in(&logs, "frontend", "错误 password=hunter2").unwrap();
    assert!(name.starts_with("crash-") && name.ends_with(".log"));
    let list = crash_log::list_in(&logs);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, name);
    assert!(list[0].size > 0);
    let text = crash_log::read_in(&logs, &name).unwrap();
    assert!(text.contains("LmDesk 崩溃日志"));
    assert!(!text.contains("hunter2"), "落盘前必须脱敏: {text}");
    // 导出单份与全部
    let dest = dir.join("out.log");
    let bytes = crash_log::export_in(&logs, Some(&name), &dest).unwrap();
    assert_eq!(bytes as usize, std::fs::read_to_string(&dest).unwrap().len());
    let dest_all = dir.join("all.txt");
    crash_log::export_in(&logs, None, &dest_all).unwrap();
    assert!(std::fs::read_to_string(&dest_all).unwrap().contains(&name));
    // 扩展名与目录校验
    assert!(crash_log::export_in(&logs, None, &dir.join("x.exe")).is_err());
    assert!(crash_log::export_in(&logs, None, &dir.join("nope/x.log")).is_err());
    // 清空
    assert_eq!(crash_log::clear_in(&logs).unwrap(), 1);
    assert!(crash_log::list_in(&logs).is_empty());
    assert!(crash_log::export_in(&logs, None, &dest_all).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_rejects_path_traversal() {
    let dir = super::temp_dir("crash-traversal");
    for bad in ["../crash-x.log", "crash-../x.log", "/etc/passwd", "other.log", "crash-x.txt"] {
        assert!(crash_log::read_in(&dir, bad).is_err(), "应拒绝: {bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rotation_keeps_latest_only() {
    let dir = super::temp_dir("crash-rotate");
    let logs = dir.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    for i in 0..60 {
        std::fs::write(logs.join(format!("crash-20260101-0000{i:02}-1-000.log")), "x").unwrap();
    }
    crash_log::rotate_in(&logs, crash_log::MAX_LOG_FILES);
    let names: Vec<_> = crash_log::list_in(&logs).into_iter().map(|i| i.name).collect();
    assert_eq!(names.len(), crash_log::MAX_LOG_FILES);
    assert!(names[0].contains("000059"), "最新在前: {names:?}");
    assert!(!names.iter().any(|n| n.contains("000000")), "最旧应删: {names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oversized_log_is_truncated() {
    let dir = super::temp_dir("crash-truncate");
    let logs = dir.join("logs");
    let big = "错".repeat(crash_log::MAX_LOG_BYTES);
    let name = crash_log::write_log_in(&logs, "rust-panic", &big).unwrap();
    let text = crash_log::read_in(&logs, &name).unwrap();
    assert!(text.len() <= crash_log::MAX_LOG_BYTES + 128, "len={}", text.len());
    assert!(text.contains("已截断"));
    let _ = std::fs::remove_dir_all(&dir);
}
