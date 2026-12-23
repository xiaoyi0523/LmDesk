//! lm-monitor 平台分支补充测试：PATH 注入假脚本覆盖外部命令成功/失败/
//! 回退分支；HOME 指向临时目录测回收站。环境变量是进程级状态，
//! 整个文件只用一个测试串行执行。

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use lm_monitor::disk::trash_local;
use lm_monitor::platform::*;

fn write_script(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn platform_fake_all() {
    let root = std::env::temp_dir().join(format!("lmplat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin");
    let home = root.join("home");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let old_path = std::env::var_os("PATH");
    let old_home = std::env::var_os("HOME");

    // ---- 无任何工具 ----
    std::env::set_var("PATH", &bin);
    std::env::set_var("HOME", &home);
    assert_eq!(platform_name(), "linux");
    let caps = capabilities();
    assert_eq!(caps.platform, "linux");
    assert!(!caps.smart.supported);
    assert!(caps.smart.reason.unwrap().contains("smartctl"));
    let conns = collect_connections();
    assert!(!conns.support.supported && conns.connections.is_empty());
    let gpu = collect_gpu();
    assert!(!gpu.support.supported && gpu.gpus.is_empty());
    let smart = collect_smart_refresh();
    assert!(!smart.support.supported);
    assert!(smart.support.reason.as_deref().unwrap().contains("smartctl"));
    // 缓存命中：不刷新直接返回同一报告
    let cached = collect_smart();
    assert_eq!(cached.support.reason, smart.support.reason);
    let some_file = root.join("held.txt");
    std::fs::write(&some_file, b"x").unwrap();
    let holders = collect_file_holders(&some_file.to_string_lossy());
    assert!(!holders.support.supported);
    assert!(!collect_file_holders("/definitely/not/here").support.supported);
    assert!(set_process_priority(123, 5).is_err());
    assert!(set_process_priority(123, 99).is_err());
    assert!(run_timeout("lmdesk-no-such-tool", &[], Duration::from_secs(1)).is_err());

    // ---- ss 成功 ----
    write_script(&bin, "ss", "echo 'tcp ESTAB 0 0 10.0.0.1:22 10.0.0.2:5000 users:((\"sshd\",pid=123,fd=3))'");
    let conns = collect_connections();
    assert!(conns.support.supported);
    assert_eq!(conns.source_command, "ss -tunap");
    assert_eq!(conns.connections[0].pid, Some(123));
    // ss 空结果回退 netstat
    write_script(&bin, "ss", "echo 'Netid State Recv-Q Send-Q Local Peer'");
    write_script(&bin, "netstat", "echo 'tcp 0 0 10.0.0.1:80 10.0.0.2:6000 ESTABLISHED 456/nginx'");
    let conns = collect_connections();
    assert_eq!(conns.source_command, "netstat -tunap");
    assert_eq!(conns.connections[0].process_name.as_deref(), Some("nginx"));
    // 两者都失败
    write_script(&bin, "ss", "echo boom >&2; exit 1");
    write_script(&bin, "netstat", "echo boom >&2; exit 1");
    assert!(!collect_connections().support.supported);

    // ---- GPU ----
    write_script(&bin, "nvidia-smi", "echo 'NVIDIA RTX 4090, 55, 8000, 24564, 65, 320.5'");
    let gpu = collect_gpu();
    assert!(gpu.support.supported && gpu.gpus.len() == 1);
    write_script(&bin, "nvidia-smi", "exit 0");
    assert!(!collect_gpu().support.supported);
    write_script(&bin, "nvidia-smi", "echo 'NVIDIA RTX, 1, 2, 3, 4, 5'; exit 1");
    assert!(!collect_gpu().support.supported);

    // ---- SMART ----
    write_script(&bin, "smartctl", "echo '{\"devices\":[]}'");
    let smart = collect_smart_refresh();
    assert!(!smart.support.supported);
    assert!(smart.support.reason.as_deref().unwrap().contains("未扫到"));
    write_script(
        &bin,
        "smartctl",
        "case \"$1\" in --scan) echo '{\"devices\":[{\"name\":\"/dev/sda\",\"type\":\"sat\"},{\"name\":\"/dev/nvme0\"}]}';; \
         *) echo '{\"model_name\":\"SSD\",\"smart_status\":{\"passed\":true},\"temperature\":{\"current\":40}}';; esac",
    );
    let smart = collect_smart_refresh();
    assert!(smart.support.supported, "{:?}", smart.support.reason);
    assert_eq!(smart.devices.len(), 2);
    assert!(capabilities().smart.supported);
    write_script(
        &bin,
        "smartctl",
        "case \"$1\" in --scan) echo '{\"devices\":[{\"name\":\"/dev/sda\"}]}';; *) echo 'not json';; esac",
    );
    let smart = collect_smart_refresh();
    assert!(!smart.support.supported);
    assert!(smart.support.reason.as_deref().unwrap().contains("读取失败"));

    // ---- 文件占用 ----
    write_script(&bin, "lsof", "printf 'p123\\ncsshd\\nu0\\nf3\\n'");
    let holders = collect_file_holders(&some_file.to_string_lossy());
    assert!(holders.support.supported && holders.holders.len() == 1);
    write_script(&bin, "lsof", "exit 1");
    let holders = collect_file_holders(&some_file.to_string_lossy());
    assert!(holders.support.supported && holders.holders.is_empty());
    write_script(&bin, "lsof", "echo denied >&2; exit 1");
    assert!(!collect_file_holders(&some_file.to_string_lossy()).support.supported);

    // ---- renice ----
    write_script(&bin, "renice", "echo done; exit 0");
    assert!(set_process_priority(123, -5).is_ok());
    write_script(&bin, "renice", "echo 'not permitted'; exit 1");
    let err = set_process_priority(123, 5).unwrap_err();
    assert!(err.contains("renice 失败"), "{err}");
    write_script(&bin, "renice", "echo denied >&2; exit 1");
    assert!(set_process_priority(123, 5).is_err());

    // ---- run_timeout 各分支 ----
    write_script(&bin, "slowtool", "/bin/sleep 5");
    let err = run_timeout("slowtool", &[], Duration::from_millis(150)).unwrap_err();
    assert!(err.contains("超时"), "{err}");
    write_script(&bin, "outtool", "echo hello; exit 3");
    let (out, code) = run_timeout("outtool", &[], Duration::from_secs(5)).unwrap();
    assert_eq!(out.trim(), "hello");
    assert_eq!(code, Some(3));
    write_script(&bin, "errtool", "echo badness >&2; exit 2");
    let err = run_timeout("errtool", &[], Duration::from_secs(5)).unwrap_err();
    assert!(err.contains("badness"), "{err}");
    write_script(&bin, "bigtool", "/usr/bin/head -c 5000000 /dev/zero");
    let (out, _) = run_timeout("bigtool", &[], Duration::from_secs(10)).unwrap();
    assert_eq!(out.len(), 4 * 1024 * 1024);

    // ---- 回收站 ----
    let trash_files = home.join(".local/share/Trash/files");
    let f1 = root.join("a.txt");
    std::fs::write(&f1, b"hello").unwrap();
    trash_local(&f1.to_string_lossy()).unwrap();
    assert!(!f1.exists());
    assert_eq!(std::fs::read(trash_files.join("a.txt")).unwrap(), b"hello");
    // 同名碰撞自动改名
    std::fs::write(&f1, b"second").unwrap();
    trash_local(&f1.to_string_lossy()).unwrap();
    assert!(trash_files.join("a.txt.1").exists() || trash_files.join("a.1.txt").exists());
    // 目录（含嵌套与内部符号链接）
    let dir = root.join("mydir");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/x.txt"), b"x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hostname", dir.join("link")).unwrap();
    trash_local(&dir.to_string_lossy()).unwrap();
    assert!(!dir.exists());
    assert!(trash_files.join("mydir/sub/x.txt").exists());
    // 断链本身可删
    let broken = root.join("broken-link");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/definitely/not/target", &broken).unwrap();
    trash_local(&broken.to_string_lossy()).unwrap();
    assert!(broken.symlink_metadata().is_err());
    // 禁删 / 不存在 / 根路径 / 已在回收站
    assert!(trash_local("/etc/hosts").unwrap_err().contains("禁删"));
    assert!(trash_local(&root.join("nope.txt").to_string_lossy()).unwrap_err().contains("不存在"));
    assert!(trash_local("/").is_err());
    let in_trash = trash_files.join("a.txt");
    assert!(trash_local(&in_trash.to_string_lossy()).unwrap_err().contains("回收站"));
    // 回收站位于待删目录内
    let outer = root.join("outer");
    let inner_home = outer.join("home");
    std::fs::create_dir_all(&inner_home).unwrap();
    std::env::set_var("HOME", &inner_home);
    assert!(trash_local(&outer.to_string_lossy()).unwrap_err().contains("回收站位于"));
    assert!(outer.exists());
    // 无 HOME
    std::env::remove_var("HOME");
    let f2 = root.join("b.txt");
    std::fs::write(&f2, b"b").unwrap();
    assert!(trash_local(&f2.to_string_lossy()).unwrap_err().contains("HOME"));
    std::env::set_var("HOME", &home);
    // 跨文件系统（/dev/shm tmpfs -> /tmp）：复制校验路径
    let shm = PathBuf::from(format!("/dev/shm/lmtrash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&shm);
    if std::fs::create_dir_all(shm.join("sub")).is_ok() {
        std::fs::write(shm.join("cross.txt"), b"cross-data").unwrap();
        std::fs::write(shm.join("sub/y.txt"), b"y").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hostname", shm.join("clink")).unwrap();
        trash_local(&shm.join("cross.txt").to_string_lossy()).unwrap();
        assert_eq!(std::fs::read(trash_files.join("cross.txt")).unwrap(), b"cross-data");
        trash_local(&shm.to_string_lossy()).unwrap();
        assert!(!shm.exists());
        let moved = trash_files.join(shm.file_name().unwrap());
        assert!(moved.join("sub/y.txt").exists());
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_link(moved.join("clink")).unwrap(),
            PathBuf::from("/etc/hostname")
        );
    }
    let _ = std::fs::remove_dir_all(&shm);

    // 恢复环境
    match old_path {
        Some(p) => std::env::set_var("PATH", p),
        None => std::env::remove_var("PATH"),
    }
    match old_home {
        Some(h) => std::env::set_var("HOME", h),
        None => std::env::remove_var("HOME"),
    }
    let _ = std::fs::remove_dir_all(&root);
}
