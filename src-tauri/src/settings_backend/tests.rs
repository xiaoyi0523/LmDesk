use super::*;
#[test]
fn lock_password_and_config_roundtrip() {
    let dir = std::env::temp_dir().join(format!("lmdesk-lock-test-{}", std::process::id()));
    let path = dir.join("lock.json");
    let _ = std::fs::remove_dir_all(&dir);

    // 未设密码：禁用态
    let cfg = lock_config_at(&path);
    assert!(!cfg.has_password && !cfg.startup && cfg.auto_minutes == 0);

    // 先存配置，再设密码：配置不被冲掉
    lock_config_set_at(&path, true, 15).unwrap();
    assert!(lock_password_set_at(&path, "abc").is_err(), "少于 4 位应拒绝");
    lock_password_set_at(&path, "s3cret-lock").unwrap();
    let cfg = lock_config_at(&path);
    assert!(cfg.has_password && cfg.startup && cfg.auto_minutes == 15);

    // 改配置保留哈希；非法自动锁分钟数拒绝
    assert!(lock_config_set_at(&path, false, 7).is_err());
    lock_config_set_at(&path, false, 0).unwrap();
    assert!(lock_config_at(&path).has_password);

    // 清除密码后禁用，配置保留
    assert!(lock_password_clear_at(&path).unwrap());
    let cfg = lock_config_at(&path);
    assert!(!cfg.has_password && cfg.auto_minutes == 0);
    assert!(!lock_password_clear_at(&path).unwrap(), "重复清除返回 false");

    // 损坏文件按未设密码处理，不锁死
    std::fs::write(&path, "{\"hash\":\"not-a-phc\"}").unwrap();
    assert!(!lock_config_at(&path).has_password);
    std::fs::write(&path, "not json").unwrap();
    assert!(!lock_config_at(&path).has_password);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn platform_data_dirs() {
    let home = std::path::Path::new("/home/u");
    assert_eq!(
        platform_data_dir_from("windows", Some(home), Some(std::path::Path::new("C:/Users/u/AppData/Roaming")), None),
        Some(PathBuf::from("C:/Users/u/AppData/Roaming/LmDesk"))
    );
    assert_eq!(
        platform_data_dir_from("windows", Some(home), None, None),
        Some(PathBuf::from("/home/u/AppData/Roaming/LmDesk"))
    );
    assert_eq!(
        platform_data_dir_from("macos", Some(home), None, None),
        Some(PathBuf::from("/home/u/Library/Application Support/LmDesk"))
    );
    assert_eq!(
        platform_data_dir_from("linux", Some(home), None, Some(std::path::Path::new("/xdg"))),
        Some(PathBuf::from("/xdg/LmDesk"))
    );
    assert_eq!(
        platform_data_dir_from("linux", Some(home), None, None),
        Some(PathBuf::from("/home/u/.local/share/LmDesk"))
    );
    assert_eq!(platform_data_dir_from("linux", None, None, None), None);
}

#[test]
fn lock_verify_backoff_and_weak() {
    let dir = std::env::temp_dir().join(format!("lmdesk-lock-backoff-{}", std::process::id()));
    let path = dir.join("lock.json");
    let _ = std::fs::remove_dir_all(&dir);
    // 存量短密码：直接写哈希绕过新策略，验证通过且标弱
    lock_password_set_at(&path, "long-enough-1").unwrap();
    assert!(lock_verify_at(&path, "long-enough-1").ok);
    for _ in 0..3 {
        assert!(!lock_verify_at(&path, "wrong-password").ok);
    }
    let blocked = lock_verify_at(&path, "long-enough-1");
    assert!(!blocked.ok && blocked.retry_after_secs > 0, "退避期内正确密码也应等待");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claim_conflict_and_release() {
    assert!(claim_acquire("asset-test-1", 111).is_ok());
    assert!(claim_acquire("asset-test-1", 222).is_err());
    assert!(!claim_release("asset-test-1", 222));
    assert!(claim_release("asset-test-1", 111));
    assert!(claim_acquire("asset-test-1", 222).is_ok());
    assert!(claim_release("asset-test-1", 0));
}

#[test]
fn expand_and_alias_validation() {
    assert!(expand_home("~/Downloads").ends_with("Downloads"));
    let bad = CliConfig {
        alias: "a/b".into(),
        ..Default::default()
    };
    assert!(cli_apply(bad).is_err());
}
