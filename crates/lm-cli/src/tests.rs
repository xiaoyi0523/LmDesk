//! lm-cli 单测（自 lib.rs 拆出，保单文件行数上限）。
use super::*;

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn help_and_version() {
    assert_eq!(run_with_prog("myalias", &args(&["help"])), 0);
    assert_eq!(run_with_prog("myalias", &args(&["version"])), 0);
    assert_eq!(run_with_prog("myalias", &args(&["nope"])), EXIT_USAGE);
    assert_eq!(run_with_prog("myalias", &args(&["open"])), EXIT_USAGE);
    assert!(help_text("myalias").contains("myalias prefill"));
    assert!(!help_text("myalias").contains("lmdesk prefill"));
    assert!(subcommand_help("myalias", "send").contains("不自动回车"));
}

#[test]
fn parse_strict() {
    // send 多词全部拼接（positional 保留全部词）
    let p = parse_args(&args(&["send", "ssh-1", "echo", "hello", "world"])).unwrap();
    assert_eq!(p.positional, args(&["ssh-1", "echo", "hello", "world"]));
    // --id + 文本
    let p = parse_args(&args(&["prefill", "--id", "a1", "ls", "-la"])).unwrap();
    assert_eq!(p.id.as_deref(), Some("a1"));
    assert_eq!(p.positional, args(&["ls", "-la"]));
    // 多余/缺失/未知一律用法错误
    for bad in [
        vec!["list", "extra"],
        vec!["open", "a", "b"],
        vec!["open", "--id", "a1", "name"],
        vec!["send", "ssh-1"],
        vec!["send", "ssh-1", "--stdin", "text"],
        vec!["status", "--bogus"],
        vec!["status", "--timeout"],
        vec!["status", "--timeout", "abc"],
        vec!["status", "--timeout", "-1"],
        vec!["list", "--id", "a1"],
        vec!["claim"],
    ] {
        assert_eq!(
            parse_args(&args(&bad)).unwrap_err().exit,
            EXIT_USAGE,
            "{bad:?}"
        );
    }
    let p = parse_args(&args(&["status", "--json", "--timeout=1.5"])).unwrap();
    assert!(p.json);
    assert_eq!(p.timeout, Some(Duration::from_secs_f64(1.5)));
    let p = parse_args(&args(&["send", "--help"])).unwrap();
    assert_eq!(p.help_for.as_deref(), Some("send"));
}

#[test]
fn log_never_contains_text_and_rotates() {
    let dir = std::env::temp_dir().join(format!("lm-cli-log-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    write_log(&dir, "info", "req-1", "prefill", Some("asset-9"), 12, "ok");
    let text = std::fs::read_to_string(dir.join("cli.log")).unwrap();
    assert!(text.contains("request_id=req-1"));
    assert!(text.contains("cmd=prefill"));
    assert!(text.contains("target=asset-9"));
    assert!(!text.contains("SYNTHETIC_SECRET"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("cli.log"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    // 超 1MB 滚动保留 1 份
    std::fs::write(dir.join("cli.log"), vec![b'x'; (LOG_MAX_BYTES + 1) as usize]).unwrap();
    write_log(&dir, "info", "req-2", "list", None, 1, "ok");
    assert!(dir.join("cli.log.1").exists());
    assert!(std::fs::metadata(dir.join("cli.log")).unwrap().len() < 1024);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sanitize_redacts() {
    let s = sanitize_error("failed token=abc123 password: hunter2 ok");
    assert!(!s.contains("abc123"), "{s}");
    assert!(!s.contains("hunter2"), "{s}");
}

#[test]
fn lease_roundtrip() {
    let dir = std::env::temp_dir().join(format!("lm-cli-lease-{}", uuid::Uuid::new_v4()));
    save_lease_in(&dir, "asset/1", "lease-xyz", Some(&json!(123))).unwrap();
    assert_eq!(load_lease_in(&dir, "asset/1").as_deref(), Some("lease-xyz"));
    assert_eq!(load_lease_in(&dir, "other"), None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(lease_path_in(&dir, "asset/1"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    delete_lease_in(&dir, "asset/1");
    assert_eq!(load_lease_in(&dir, "asset/1"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn platform_dir_branches() {
    let home = Path::new("/home/u");
    // XDG 无 HOME 仍可解析；两者皆无返回 None 不拼相对路径
    assert_eq!(
        platform_data_dir_from("linux", None, None, Some(Path::new("/xdg"))),
        Some(PathBuf::from("/xdg/LmDesk"))
    );
    assert_eq!(platform_data_dir_from("linux", None, None, None), None);
    assert_eq!(
        platform_data_dir_from("windows", None, Some(Path::new("C:/Roaming")), None),
        Some(PathBuf::from("C:/Roaming/LmDesk"))
    );
    assert_eq!(platform_data_dir_from("windows", None, None, None), None);
    assert_eq!(
        platform_data_dir_from("macos", Some(home), None, None),
        Some(PathBuf::from("/home/u/Library/Application Support/LmDesk"))
    );
}

#[test]
fn request_without_token_fails_fast() {
    let dir = std::env::temp_dir().join(format!("lm-cli-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("LMDESK_DATA_DIR", &dir);
    let err = request_full("status", None, None, None, Duration::from_secs(3)).unwrap_err();
    assert_eq!(err.exit, EXIT_CONNECTION);
    assert_eq!(err.category, "token");
    assert!(!err.message.contains("解锁连接库，再重试"), "{}", err.message);
    std::env::remove_var("LMDESK_DATA_DIR");
}

#[test]
fn parse_diagnose() {
    let p = parse_args(&args(&["diagnose", "--json"])).unwrap();
    assert_eq!(p.cmd, "diagnose");
    let p = parse_args(&args(&["diagnose", "--id", "a1"])).unwrap();
    assert_eq!(p.id.as_deref(), Some("a1"));
    assert_eq!(parse_args(&args(&["diagnose", "a", "b"])).unwrap_err().exit, EXIT_USAGE);
    assert_eq!(parse_args(&args(&["diagnose", "--id", "a1", "name"])).unwrap_err().exit, EXIT_USAGE);
    assert!(help_text("lmdesk").contains("diagnose"));
    assert!(subcommand_help("lmdesk", "diagnose").contains("只读"));
}
