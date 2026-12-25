use super::*;
use super::path_env::{path_rc_line, remove_rc_path_lines, upsert_rc_path_line, ShellKind};

fn temp_root(tag: &str) -> PathBuf {
    use rand::RngCore;
    let mut buf = [0u8; 6];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let suffix: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    let dir = std::env::temp_dir().join(format!("lmdesk-cli-test-{tag}-{}-{suffix}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 假目标二进制：--cli version 时打印版本（模拟应用本体）。
fn fake_target(dir: &std::path::Path) -> PathBuf {
    let p = dir.join("fake-app");
    std::fs::write(&p, "#!/bin/sh\nif [ \"$1\" = \"--cli\" ] && [ \"$2\" = \"version\" ]; then echo 'lmdesk 9.9.9'; exit 0; fi\nexit 1\n").unwrap();
    set_executable(&p);
    p
}

fn test_env(root: &std::path::Path, target: PathBuf) -> InstallEnv {
    InstallEnv {
        config_dir: root.join("cli"),
        bin_dir: root.join("bin"),
        legacy_bin_dirs: vec![root.join("legacy-bin")],
        target_candidates: vec![(target, true)],
        path_ops: false,
    }
}

fn cfg(alias: &str, enabled: bool) -> CliConfig {
    CliConfig { enabled, alias: alias.into(), claim: false, log_level: "info".into() }
}

#[cfg(unix)]
#[test]
fn third_party_file_never_deleted_or_overwritten() {
    let root = temp_root("third");
    let env = test_env(&root, fake_target(&root));
    // 先正常安装 lmdesk
    let r = apply_inner(&env, cfg("lmdesk", true), &run_version_check);
    assert!(r.ok, "{:?}", r.error);
    let old_shim = env.bin_dir.join("lmdesk");
    assert!(is_owned_shim(&old_shim));
    let config_before = std::fs::read_to_string(env.config_dir.join("config.json")).unwrap();

    // 新别名处放第三方文件，改别名必须失败且旧入口/旧配置/第三方文件全保留
    let third = env.bin_dir.join("other");
    std::fs::write(&third, "not lmdesk\n").unwrap();
    let r = apply_inner(&env, cfg("other", true), &run_version_check);
    assert!(!r.ok);
    assert!(is_owned_shim(&old_shim), "旧 shim 不能因失败消失");
    assert_eq!(std::fs::read_to_string(&third).unwrap(), "not lmdesk\n");
    assert_eq!(
        std::fs::read_to_string(env.config_dir.join("config.json")).unwrap(),
        config_before,
        "失败不能改 config"
    );

    // 禁用时别名指向第三方文件：只删自有 shim，第三方保留
    let r = apply_inner(&env, cfg("other", false), &run_version_check);
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(std::fs::read_to_string(&third).unwrap(), "not lmdesk\n");
    assert!(!old_shim.exists(), "自有旧 shim 应被禁用清理");
    assert!(r.note.as_deref().unwrap_or("").contains("已保留未删"));
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn failed_self_check_preserves_old_shim_and_config() {
    let root = temp_root("fail");
    let env = test_env(&root, fake_target(&root));
    assert!(apply_inner(&env, cfg("lmdesk", true), &run_version_check).ok);
    let old_shim = env.bin_dir.join("lmdesk");
    let shim_before = std::fs::read_to_string(&old_shim).unwrap();
    let config_before = std::fs::read_to_string(env.config_dir.join("config.json")).unwrap();

    // 目标坏掉（自检必败）时改别名：旧 shim 与配置原样
    let broken = root.join("broken-app");
    std::fs::write(&broken, "#!/bin/sh\nexit 42\n").unwrap();
    set_executable(&broken);
    let env2 = test_env(&root, broken);
    let r = apply_inner(&env2, cfg("newname", true), &run_version_check);
    assert!(!r.ok);
    assert_eq!(std::fs::read_to_string(&old_shim).unwrap(), shim_before);
    assert!(!env.bin_dir.join("newname").exists());
    assert_eq!(
        std::fs::read_to_string(env.config_dir.join("config.json")).unwrap(),
        config_before
    );
    // 临时文件不残留
    let leftovers: Vec<_> = std::fs::read_dir(&env.bin_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains("lmdesk-tmp"))
        .collect();
    assert!(leftovers.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn alias_change_cleans_owned_legacy_shim_only() {
    let root = temp_root("legacy");
    let env = test_env(&root, fake_target(&root));
    assert!(apply_inner(&env, cfg("lmdesk", true), &run_version_check).ok);
    // 旧位置自有 shim + 第三方文件
    let legacy = &env.legacy_bin_dirs[0];
    std::fs::create_dir_all(legacy).unwrap();
    std::fs::write(legacy.join("lmdesk"), format!("# {SHIM_MARKER}\n")).unwrap();
    std::fs::write(legacy.join("keepme"), "third party\n").unwrap();

    let r = apply_inner(&env, cfg("lmd", true), &run_version_check);
    assert!(r.ok, "{:?}", r.error);
    assert!(is_owned_shim(&env.bin_dir.join("lmd")));
    assert!(!env.bin_dir.join("lmdesk").exists(), "旧别名自有 shim 应清理");
    assert!(!legacy.join("lmdesk").exists(), "旧位置自有 shim 应迁移清理");
    assert_eq!(std::fs::read_to_string(legacy.join("keepme")).unwrap(), "third party\n");
    let saved = load_config_at(&env.config_dir);
    assert!(saved.from_file && saved.config.alias == "lmd");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn config_missing_or_corrupt_defaults_with_note() {
    let root = temp_root("cfg");
    let load = load_config_at(&root.join("nope"));
    assert!(!load.from_file && load.config.enabled && load.note.is_some());
    let dir = root.join("cli");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "not json").unwrap();
    let load = load_config_at(&dir);
    assert!(!load.from_file && load.note.unwrap().contains("损坏"));
    // 部分字段也能读（serde default）
    std::fs::write(dir.join("config.json"), "{\"enabled\":false}").unwrap();
    let load = load_config_at(&dir);
    assert!(load.from_file && !load.config.enabled && load.config.alias == "lmdesk");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn lease_expiry_reaped_on_access_and_release_rules() {
    let asset = format!("lease-test-{}", std::process::id());
    // 用过去时间建一条已过期租约（ttl 10s，now=1000）
    let old = lease::claim_lease_at(&asset, "old holder", 0, 10, 1000).unwrap();
    assert_eq!(old.lease_id.len(), 32);
    // 任何访问自动回收：validate 失效、list 无此条、可重新认领
    assert!(!validate_lease(&asset, &old.lease_id));
    assert!(list_claims().iter().all(|l| l.asset_id != asset));
    let id = claim_lease(&asset, "new holder").unwrap();
    assert!(validate_lease(&asset, &id));
    // 占用中再认领被拒
    assert!(claim_lease(&asset, "third").is_err());
    // 错误 lease_id 不能释放，正确可以；force 无条件
    assert!(!release_lease(&asset, Some("deadbeef"), false));
    assert!(!release_lease(&asset, None, false));
    assert!(release_lease(&asset, Some(&id), false));
    let id2 = claim_lease(&asset, "again").unwrap();
    assert!(validate_lease(&asset, &id2));
    assert!(release_lease(&asset, None, true));
    assert!(reap_expired() <= usize::MAX);
}

#[test]
fn path_segments_preserve_spaces_and_only_touch_own() {
    let value = r"C:\Program Files\Git\cmd;C:\Users\a b\AppData\Local\LmDesk\bin;D:\tools";
    // 已含（含空格段）不重复加
    let (v, changed) = path_value_upsert(value, r"C:\Users\a b\AppData\Local\LmDesk\bin");
    assert!(!changed && v == value);
    // 追加保留原样
    let (v, changed) = path_value_upsert(value, r"E:\new dir\bin");
    assert!(changed && v == format!(r"{value};E:\new dir\bin"));
    // 只删自己段，含空格的他人段逐字保留
    let (v, changed) = path_value_remove(&v, r"E:\new dir\bin");
    assert!(changed && v == value);
    let (v, changed) = path_value_remove(value, r"C:\Users\a b\AppData\Local\LmDesk\bin");
    assert!(changed && v == r"C:\Program Files\Git\cmd;D:\tools");
    // 不存在不变化
    let (_, changed) = path_value_remove(value, r"Z:\nope");
    assert!(!changed);
    // 空值
    assert_eq!(path_value_upsert("", r"C:\a b"), (r"C:\a b".to_string(), true));
}

#[test]
fn reg_query_parse_keeps_full_value_and_type() {
    let out = "\r\nHKEY_CURRENT_USER\\Environment\r\n    Path    REG_EXPAND_SZ    C:\\Program Files\\Git\\cmd;%USERPROFILE%\\bin;C:\\a b\\bin\r\n\r\n";
    let (ty, value) = parse_reg_path_output(out).unwrap();
    assert_eq!(ty, "REG_EXPAND_SZ");
    assert_eq!(value, r"C:\Program Files\Git\cmd;%USERPROFILE%\bin;C:\a b\bin");
    assert!(parse_reg_path_output("no path here").is_none());
}

#[test]
fn pathext_candidates_cover_cmd_bat() {
    let c = pathext_candidates("lmdesk", Some(".COM;.EXE;.BAT;.CMD"));
    for want in ["lmdesk.exe", "lmdesk.cmd", "lmdesk.bat"] {
        assert!(c.iter().any(|x| x.eq_ignore_ascii_case(want)), "{c:?}");
    }
    assert_eq!(pathext_candidates("lmdesk.cmd", None), vec!["lmdesk.cmd"]);
}

#[test]
fn rc_marker_line_updates_stale_dir_and_quotes_spaces() {
    let old_line = path_rc_line(ShellKind::Zsh, std::path::Path::new("/old dir/bin"));
    let text = format!("# user rc\nexport EDITOR=vim\n{old_line}\n");
    let new_line = path_rc_line(ShellKind::Zsh, std::path::Path::new("/home/u/.local/bin"));
    let (next, changed) = upsert_rc_path_line(&text, &new_line);
    assert!(changed);
    assert!(next.contains("/home/u/.local/bin") && !next.contains("/old dir/bin"));
    assert!(next.contains("export EDITOR=vim"));
    // 幂等
    let (again, changed) = upsert_rc_path_line(&next, &new_line);
    assert!(!changed && again == next);
    // 移除只删标记行
    let (removed, changed) = remove_rc_path_lines(&next);
    assert!(changed && removed.contains("EDITOR") && !removed.contains("LmDesk"));
    // fish 含空格路径被单引号引用
    let fish = path_rc_line(ShellKind::Fish, std::path::Path::new("/my dir/bin"));
    assert!(fish.contains("'/my dir/bin'"), "{fish}");
    let zsh = path_rc_line(ShellKind::Zsh, std::path::Path::new("/my dir/bin"));
    assert!(zsh.contains("'/my dir/bin'"), "{zsh}");
}
