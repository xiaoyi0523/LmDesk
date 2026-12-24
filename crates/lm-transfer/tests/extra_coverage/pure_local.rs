use super::*;

// ---------- 纯函数 / 本地往返 ----------

#[test]
pub(super) fn ftp_params_and_list_parsing() {
    for (raw, want) in [
        ("", FtpMode::Auto), ("auto", FtpMode::Auto), ("自动", FtpMode::Auto),
        ("passive", FtpMode::Passive), ("pasv", FtpMode::Passive), ("被动", FtpMode::Passive),
        ("true", FtpMode::Passive), ("active", FtpMode::Active), ("port", FtpMode::Active),
        ("主动", FtpMode::Active), ("false", FtpMode::Active),
    ] {
        assert_eq!(FtpMode::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(FtpMode::parse("bogus").is_err());
    for (raw, want) in [
        ("", FtpTlsMode::None), ("none", FtpTlsMode::None), ("plain", FtpTlsMode::None),
        ("explicit", FtpTlsMode::Explicit), ("ftps", FtpTlsMode::Explicit),
        ("tls", FtpTlsMode::Explicit), ("implicit", FtpTlsMode::Implicit),
    ] {
        assert_eq!(FtpTlsMode::parse(raw).unwrap(), want, "{raw}");
    }
    assert!(FtpTlsMode::parse("bogus").is_err());
    assert_eq!(FtpTlsMode::from_extra_value(None).unwrap(), FtpTlsMode::None);
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&serde_json::json!(true))).unwrap(),
        FtpTlsMode::Explicit
    );
    assert_eq!(
        FtpTlsMode::from_extra_value(Some(&serde_json::json!(false))).unwrap(),
        FtpTlsMode::None
    );
    assert!(FtpTlsMode::from_extra_value(Some(&serde_json::json!(42))).is_err());

    let base = || FtpParams {
        host: "127.0.0.1".into(),
        port: 21,
        username: "tester".into(),
        ..Default::default()
    };
    assert!(base().validate().is_ok());
    let mut p = base();
    p.host = "a b".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.port = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.username = "".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_server_name = Some(" ".into());
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_insecure_skip_verify = true;
    assert!(p.validate().is_err());
    let mut p = base();
    p.connect_timeout_secs = 0;
    assert!(p.validate().is_err());
    let mut p = base();
    p.proxy = Some(FtpProxy { kind: "bogus".into(), host: "h".into(), port: 1, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.proxy = Some(FtpProxy { kind: "socks5".into(), host: "".into(), port: 0, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.mode = FtpMode::Active;
    p.proxy = Some(FtpProxy { kind: "http".into(), host: "h".into(), port: 8080, username: None, password: None });
    assert!(p.validate().is_err());
    let mut p = base();
    p.encoding = "bogus-encoding".into();
    assert!(p.validate().is_err());
    let mut p = base();
    p.tls_mode = FtpTlsMode::Explicit;
    p.tls_insecure_skip_verify = true;
    p.tls_ca_cert_path = Some("/ca.pem".into());
    assert!(p.validate().is_err());

    // LIST 解析：Unix 文件/目录/链接/含空格、Windows、坏行
    let e = parse_list_line("-rw-r--r-- 1 alice staff 1234 Jan 01 2026 my file.txt").unwrap();
    assert_eq!(e.name, "my file.txt");
    assert_eq!(e.size, Some(1234));
    assert_eq!(e.owner.as_deref(), Some("alice"));
    assert_eq!(e.permissions, Some(0o644));
    let e = parse_list_line("drwxr-xr-x 2 alice staff 4096 Jan 01 2026 dir").unwrap();
    assert!(e.is_dir && e.size.is_none());
    let e = parse_list_line("lrwxrwxrwx 1 alice staff 7 Jan 01 2026 link -> target").unwrap();
    assert!(e.is_symlink && e.name == "link");
    let e = parse_list_line("01-01-26 11:15AM <DIR> My Dir").unwrap();
    assert!(e.is_dir && e.name == "My Dir");
    let e = parse_list_line("01-01-26 11:15PM 5678 file.txt").unwrap();
    assert_eq!(e.size, Some(5678));
    assert!(parse_list_line("").is_none());
    assert!(parse_list_line("total 12").is_none());
    assert!(parse_list_line("garbage line here").is_none());

    // MLSD 解析
    let e = parse_mlsd_line("type=file;size=42;modify=20260101120000;unix.mode=0644;unix.owner=bob; a.txt").unwrap();
    assert_eq!(e.size, Some(42));
    assert_eq!(e.permissions, Some(0o644));
    assert_eq!(e.owner.as_deref(), Some("bob"));
    assert!(e.mtime_unix.unwrap() > 0);
    let e = parse_mlsd_line("type=dir;size=4096; sub").unwrap();
    assert!(e.is_dir && e.size.is_none());
    let e = parse_mlsd_line("type=OS.unix=slink; link").unwrap();
    assert!(e.is_symlink);
    assert!(parse_mlsd_line("no facts here").is_none());
    assert_eq!(parse_mlsd_time("19700101000000"), Some(0));
    assert_eq!(parse_mlsd_time("20260101000000.123").unwrap(), 1767225600);
    assert!(parse_mlsd_time("short").is_none());
    assert!(parse_mlsd_time("abcdefghijklmn").is_none());

    // parse_dir_lines 互为回退 + parse_failed
    let lines = vec![
        "type=file;size=1; a.txt".to_string(),
        "-rw-r--r-- 1 u g 2 Jan 01 2026 b.txt".to_string(),
        "???".to_string(),
        "".to_string(),
    ];
    let entries = parse_dir_lines(&lines, true);
    assert_eq!(entries.len(), 3);
    assert!(entries[2].parse_failed);
    let entries = parse_dir_lines(&lines, false);
    assert_eq!(entries.len(), 3);
    assert_eq!(join_remote("/a/", "b"), "/a/b");
    assert_eq!(join_remote("", "b"), "/b");

    // 权限串特殊位
    assert_eq!(parse_unix_permissions("-rwsr-xr-x"), Some(0o4755));
    assert_eq!(parse_unix_permissions("drwxr-sr-t"), Some(0o2755 | 0o1000));
    assert_eq!(parse_unix_permissions("-rwSr--r--"), Some(0o4644));
    assert_eq!(parse_unix_permissions("drwxr-xr-T"), Some(0o1754));
    assert!(parse_unix_permissions("short").is_none());
    assert!(parse_unix_permissions("-rw?r--r--").is_none());
}

#[test]
pub(super) fn local_fs_branches() {
    let root = temp_root("localfs");
    std::fs::write(root.join("b.txt"), "bb").unwrap();
    std::fs::write(root.join("A.txt"), "a").unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();
    std::fs::write(root.join("dir/c.txt"), "ccc").unwrap();
    make_symlink(root.join("b.txt"), root.join("link-file"));
    make_symlink(root.join("dir"), root.join("link-dir"));
    make_symlink(root.join("gone"), root.join("broken"));

    let entries = list_local_dir(&root).unwrap();
    assert!(entries[0].is_dir, "目录在前: {entries:?}");
    assert!(entries.iter().any(|e| e.name == "link-file" && !e.is_dir));
    assert!(entries.iter().any(|e| e.name == "broken"));
    assert!(list_local_dir(&root.join("nope")).is_err());

    create_local_dir(&root.join("newdir")).unwrap();
    assert!(root.join("newdir").is_dir());
    create_local_file(&root.join("new.txt")).unwrap();
    assert!(create_local_file(&root.join("new.txt")).is_err());

    rename_local(&root.join("new.txt"), &root.join("renamed.txt")).unwrap();
    assert!(rename_local(&root.join("renamed.txt"), &root.join("b.txt")).is_err());
    assert!(rename_local(&root.join("nope"), &root.join("x")).is_err());

    copy_local(&root.join("b.txt"), &root.join("b-copy.txt")).unwrap();
    assert_eq!(std::fs::read(root.join("b-copy.txt")).unwrap(), b"bb");
    copy_local(&root.join("dir"), &root.join("dir-copy")).unwrap();
    assert_eq!(std::fs::read(root.join("dir-copy/c.txt")).unwrap(), b"ccc");
    assert!(copy_local(&root.join("dir"), &root.join("dir/inner")).is_err());
    copy_local(&root.join("link-file"), &root.join("link-copy")).unwrap();
    assert!(std::fs::symlink_metadata(root.join("link-copy")).unwrap().file_type().is_symlink());

    chmod_local(&root.join("b.txt"), 0o600, false).unwrap();
    chmod_local(&root.join("dir"), 0o750, true).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(root.join("b.txt")).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(root.join("dir/c.txt")).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    remove_local(&root.join("b-copy.txt")).unwrap();
    remove_local(&root.join("link-copy")).unwrap();
    assert!(root.join("b.txt").exists(), "删链接不删目标");
    assert!(remove_local(&root.join("dir")).is_err());
    assert!(remove_local(Path::new("/")).is_err());
    remove_local_recursive(&root.join("dir-copy")).unwrap();
    assert!(!root.join("dir-copy").exists());

    let archive = compress_local(&root.join("dir")).unwrap();
    assert!(archive.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
pub(super) fn archive_branches() {
    for (raw, fmt) in [
        ("tar.gz", ArchiveFormat::TarGz), (".tgz", ArchiveFormat::TarGz),
        ("tar", ArchiveFormat::Tar), ("ZIP", ArchiveFormat::Zip),
        ("tar.bz2", ArchiveFormat::TarBz2), ("tbz2", ArchiveFormat::TarBz2),
        ("tar.xz", ArchiveFormat::TarXz), ("txz", ArchiveFormat::TarXz),
        ("gz", ArchiveFormat::Gz), ("gzip", ArchiveFormat::Gz),
        ("bz2", ArchiveFormat::Bz2), ("xz", ArchiveFormat::Xz),
    ] {
        assert_eq!(ArchiveFormat::parse(raw).unwrap(), fmt, "{raw}");
        assert_eq!(ArchiveFormat::parse(fmt.extension()).unwrap(), fmt);
    }
    assert!(ArchiveFormat::parse("7z").is_err());
    assert!(ArchiveFormat::Gz.is_single_file());
    assert!(!ArchiveFormat::Zip.is_single_file());
    assert!(ArchiveFormat::Zip.validate_level(Some(0)).is_ok());
    assert!(ArchiveFormat::Zip.validate_level(Some(10)).is_err());
    assert!(ArchiveFormat::Tar.validate_level(Some(99)).is_ok());
    assert!(ArchiveFormat::Gz.validate_level(Some(0)).is_err());
    assert!(ArchiveFormat::Gz.validate_level(None).is_ok());

    assert_eq!(archive_format_from_path("/a/b.tar.gz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.tgz"), Some(ArchiveFormat::TarGz));
    assert_eq!(archive_format_from_path("/a/b.zip"), Some(ArchiveFormat::Zip));
    assert_eq!(archive_format_from_path("/a/b.txt"), None);
    assert_eq!(shell_quote_remote("a'b"), "'a'\\''b'");

    // 远程命令构建
    assert!(build_remote_move_command("/a", "/b").unwrap().contains("mv"));
    assert!(build_remote_move_command("", "/b").is_err());
    for fmt in [
        ArchiveFormat::TarGz, ArchiveFormat::Tar, ArchiveFormat::Zip,
        ArchiveFormat::TarBz2, ArchiveFormat::TarXz, ArchiveFormat::Gz,
        ArchiveFormat::Bz2, ArchiveFormat::Xz,
    ] {
        // 单文件格式只能压文件、打包格式压目录
        let (path, is_dir) = if fmt.is_single_file() {
            ("/data/file.txt", false)
        } else {
            ("/data/dir", true)
        };
        let cmd = build_remote_compress_command(path, fmt, Some(6), is_dir).unwrap();
        assert!(!cmd.0.is_empty(), "{fmt:?}");
        let cmd = build_remote_decompress_command(&format!("/data/a.{}", fmt.extension()), Some("/out")).unwrap();
        assert!(!cmd.0.is_empty(), "{fmt:?}");
    }
    assert!(build_remote_decompress_command("/data/a.7z", None).is_err());
    assert!(build_remote_compress_command("/data/dir", ArchiveFormat::Gz, Some(0), false).is_err());

    // 本地压缩往返全格式
    let root = temp_root("archive");
    let tree = root.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("a.txt"), "hello archive").unwrap();
    std::fs::write(tree.join("sub/b.txt"), "nested").unwrap();
    for fmt in [
        ArchiveFormat::TarGz, ArchiveFormat::Tar, ArchiveFormat::Zip,
        ArchiveFormat::TarBz2, ArchiveFormat::TarXz,
    ] {
        let archive = compress_local_with_format(&tree, fmt, Some(6)).unwrap();
        assert!(archive.exists(), "{fmt:?}");
        let dest = root.join(format!("out-{}", fmt.extension()));
        std::fs::create_dir_all(&dest).unwrap();
        decompress_local(&archive, &dest).unwrap();
        let found = dest.join("tree/a.txt").exists() || dest.join("a.txt").exists();
        assert!(found, "{fmt:?} 解压结果: {:?}", std::fs::read_dir(&dest).unwrap().count());
        // 目标已存在报错
        assert!(compress_local_with_format(&tree, fmt, None).is_err());
    }
    for fmt in [ArchiveFormat::Gz, ArchiveFormat::Bz2, ArchiveFormat::Xz] {
        let file = root.join(format!("single-{}.txt", fmt.extension()));
        std::fs::write(&file, "single content").unwrap();
        let archive = compress_local_with_format(&file, fmt, None).unwrap();
        let dest = root.join(format!("single-out-{}", fmt.extension()));
        std::fs::create_dir_all(&dest).unwrap();
        let extracted = decompress_local(&archive, &dest).unwrap();
        assert_eq!(std::fs::read(&extracted).unwrap(), b"single content");
        // 单文件格式传目录报错
        assert!(compress_local_with_format(&tree, fmt, None).is_err());
    }
    // 坏归档解压报错
    let bad = root.join("bad.tar.gz");
    std::fs::write(&bad, "not an archive").unwrap();
    assert!(decompress_local(&bad, &root.join("bad-out")).is_err());
    assert!(decompress_local(&root.join("x.7z"), &root.join("o")).is_err());

    // multi：重名报错、取消、正常
    let a = root.join("m1.txt");
    let b = root.join("m2.txt");
    std::fs::write(&a, "1").unwrap();
    std::fs::write(&b, "2").unwrap();
    let archive = root.join("multi.zip");
    compress_local_multi(&[a.clone(), b.clone()], &archive, ArchiveFormat::Zip, None, None).unwrap();
    assert!(archive.exists());
    let dup_dir = root.join("dup");
    std::fs::create_dir_all(&dup_dir).unwrap();
    let a2 = dup_dir.join("m1.txt");
    std::fs::write(&a2, "x").unwrap();
    assert!(compress_local_multi(
        &[a.clone(), a2],
        &root.join("dup.zip"),
        ArchiveFormat::Zip,
        None,
        None
    )
    .is_err());
    let cancel = TransferCancel::new();
    cancel.cancel();
    assert!(compress_local_multi(
        &[a.clone()],
        &root.join("cancel.tar.gz"),
        ArchiveFormat::TarGz,
        None,
        Some(&cancel)
    )
    .is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
pub(super) fn queue_state_machine_and_persistence() {
    let root = temp_root("queue");
    let mut q = TransferQueue::default();
    assert!(q.add(TransferDirection::Upload, PathBuf::from("/a"), " ".into(), None).is_err());
    let id = q
        .add(TransferDirection::Upload, PathBuf::from("/a"), "/r/a".into(), Some(100))
        .unwrap();
    let id2 = q
        .add(TransferDirection::Download, PathBuf::from("/b"), "/r/b".into(), None)
        .unwrap();
    assert_eq!(q.list().len(), 2);
    assert_eq!(q.next_pending().unwrap().id, id);
    assert_eq!(q.get(&id).unwrap().progress_percent(), Some(0.0));
    assert_eq!(q.get(&id2).unwrap().progress_percent(), None);
    assert!(q.get("nope").is_none());

    // 进度回调
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    q.set_progress_callback(std::sync::Arc::new(move |tid, done, total| {
        seen2.lock().unwrap().push((tid.to_string(), done, total));
    }));

    assert!(q.report_progress(&id, 10).is_err(), "pending 不能报进度");
    q.start(&id).unwrap();
    assert!(q.start(&id).is_err());
    assert!(q.remove(&id).is_err(), "running 不能删");
    q.report_progress(&id, 40).unwrap();
    q.report_progress(&id, 30).unwrap();
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 40, "单调不减");
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(q.get(&id).unwrap().progress_percent(), Some(40.0));

    q.pause(&id).unwrap();
    assert!(q.pause(&id).is_err());
    q.resume(&id).unwrap();
    q.start(&id).unwrap();
    q.complete(&id).unwrap();
    assert_eq!(q.get(&id).unwrap().transferred_bytes, 100);
    assert!(q.complete(&id).is_err());
    assert!(q.fail(&id, "x").is_err());
    assert!(q.cancel(&id).is_err());

    q.start(&id2).unwrap();
    q.fail(&id2, "网络断开").unwrap();
    assert_eq!(q.get(&id2).unwrap().error.as_deref(), Some("网络断开"));
    q.retry(&id2).unwrap();
    assert_eq!(q.get(&id2).unwrap().status, TransferStatus::Pending);
    q.cancel(&id2).unwrap();
    assert!(q.resume(&id2).is_err());

    // upsert 替换与新增
    let mut task = q.get(&id).unwrap().clone();
    task.status = TransferStatus::Running;
    q.upsert(task);
    assert_eq!(q.get(&id).unwrap().status, TransferStatus::Running);
    let mut task = q.get(&id).unwrap().clone();
    task.id = "manual".into();
    task.status = TransferStatus::Verifying;
    q.upsert(task);
    assert_eq!(q.list().len(), 3);

    // 持久化：running/verifying 加载转 interrupted；损坏主文件回退 .bak
    let path = root.join("queue.json");
    q.save(&path).unwrap();
    q.save(&path).unwrap(); // 第二次保存使 .bak 也有同一份（与 src/tests 同口径）
    let loaded = TransferQueue::load(&path);
    assert_eq!(loaded.get(&id).unwrap().status, TransferStatus::Interrupted);
    assert_eq!(loaded.get("manual").unwrap().status, TransferStatus::Interrupted);
    assert_eq!(loaded.get(&id2).unwrap().status, TransferStatus::Cancelled);
    std::fs::write(&path, "{broken").unwrap();
    let loaded = TransferQueue::load(&path);
    assert_eq!(loaded.list().len(), 3, "应回退 .bak");
    let loaded = TransferQueue::load(&root.join("missing.json"));
    assert!(loaded.list().is_empty());

    q.clear_finished();
    assert!(q.get(&id2).is_none());
    // id 仍是 running（upsert 设的），不能直接删，先取消
    assert!(q.remove(&id).is_err());
    q.cancel(&id).unwrap();
    q.remove(&id).unwrap();
    assert!(q.remove(&id).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
pub(super) fn sync_draft_log_branches() {
    let root = temp_root("sync");
    let src = root.join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.txt"), "aaa").unwrap();
    std::fs::write(src.join("sub/b.txt"), "bbbb").unwrap();
    make_symlink(src.join("a.txt"), src.join("link"));
    let entries = scan_local_dir(&src, true).unwrap();
    assert!(entries.iter().any(|e| e.rel_path == "a.txt" && !e.sha256.is_empty()));
    assert!(entries.iter().any(|e| e.rel_path == "sub" && e.is_dir));
    let entries = scan_local_dir(&src, false).unwrap();
    assert!(entries.iter().all(|e| e.sha256.is_empty()));
    assert!(scan_local_dir(&src.join("a.txt"), false).is_err());

    let entry = |rel: &str, size: u64, mtime: i64, hash: &str| FileEntryInfo {
        rel_path: rel.into(),
        size,
        mtime_secs: mtime,
        sha256: hash.into(),
        is_dir: false,
    };
    let source = vec![
        entry("new.txt", 1, 100, "h1"),
        entry("same.txt", 2, 100, "h2"),
        entry("newer.txt", 3, 200, "h3"),
        entry("older.txt", 4, 50, "h4"),
        entry("unknown.txt", 5, 100, ""),
    ];
    let target = vec![
        entry("same.txt", 2, 100, "h2"),
        entry("newer.txt", 9, 100, "hx"),
        entry("older.txt", 9, 100, "hy"),
        entry("unknown.txt", 5, 999, ""),
        entry("extra.txt", 6, 100, "h6"),
    ];
    let plan = build_sync_plan(&source, &target, "one_way", false).unwrap();
    let action = |rel: &str| plan.items.iter().find(|i| i.rel_path == rel).unwrap().action;
    assert_eq!(action("new.txt"), SyncAction::Add);
    assert_eq!(action("same.txt"), SyncAction::Skip);
    assert_eq!(action("newer.txt"), SyncAction::Overwrite);
    assert_eq!(action("older.txt"), SyncAction::Conflict);
    assert_eq!(action("unknown.txt"), SyncAction::Conflict);
    assert_eq!(action("extra.txt"), SyncAction::Delete);
    let plan = build_sync_plan(&source, &target, "one_way", true).unwrap();
    assert!(plan.first_sync_safe && !plan.notes.is_empty());
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "extra.txt").unwrap().action,
        SyncAction::Conflict
    );
    let plan = build_sync_plan(&source, &target, "two_way", false).unwrap();
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "extra.txt").unwrap().action,
        SyncAction::Add
    );
    assert_eq!(
        plan.items.iter().find(|i| i.rel_path == "newer.txt").unwrap().action,
        SyncAction::Conflict
    );
    assert!(build_sync_plan(&source, &target, "bogus", false).is_err());

    assert_eq!(conflict_rename("a.txt", &[], "2026-12-23"), "a (冲突 2026-12-23).txt");
    assert_eq!(
        conflict_rename("dir/a.txt", &["dir/a (冲突 2026-12-23).txt".into()], "2026-12-23"),
        "dir/a (冲突 2026-12-23 2).txt"
    );
    assert_eq!(conflict_rename("README", &[], "2026-12-23"), "README (冲突 2026-12-23)");

    // 草稿
    let path = root.join("drafts.json");
    let mut store = DraftStore::load(&path).unwrap();
    store.autosave("k1", "/r/a.txt", "base", "v1");
    store.autosave("k1", "/r/a.txt", "", "v2");
    store.autosave("k1", "/r/a.txt", "", "v2");
    assert_eq!(store.get("k1").unwrap().versions.len(), 1);
    assert_eq!(store.get("k1").unwrap().base_sha256, "base");
    let restored = store.restore_version("k1", 0).unwrap();
    assert_eq!(restored.content, "v1");
    assert!(store.restore_version("nope", 0).is_err());
    assert!(store.restore_version("k1", 99).is_err());
    store.save(&path).unwrap();
    let loaded = DraftStore::load(&path).unwrap();
    assert_eq!(loaded.get("k1").unwrap().content, "v1");
    assert!(loaded.get("nope").is_none());
    std::fs::write(&path, "{bad").unwrap();
    assert!(DraftStore::load(&path).is_err());
    assert!(store.remove("k1"));
    assert!(!store.remove("k1"));
    assert!(remote_conflict("a", "b"));
    assert!(!remote_conflict("", "b"));
    assert!(!remote_conflict("a", "a"));

    // 日志分块与搜索
    let log = root.join("app.log");
    let text = "第一行 error\n".repeat(200);
    std::fs::write(&log, &text).unwrap();
    let chunk = read_log_chunk(&log, 0, 10).unwrap();
    assert!(!chunk.eof);
    assert!(chunk.next_offset > 0);
    let chunk = read_log_chunk(&log, chunk.next_offset, 1024 * 1024).unwrap();
    assert!(chunk.eof);
    let chunk = read_log_chunk(&log, u64::MAX / 2, 1024).unwrap();
    assert!(chunk.text.is_empty());
    assert!(read_log_chunk(&root.join("nope.log"), 0, 1024).is_err());
    let hits = search_in_file(&log, "error", 3).unwrap();
    assert_eq!(hits.len(), 3);
    assert!(search_in_file(&log, "不存在的词组xyz", 10).unwrap().is_empty());
    assert!(search_in_file(&log, "", 10).is_err());

    // 服务器间计划
    let plan = server_transfer_plan("A", "/a/f", "B", "root", "10.0.0.1", 0, "/b/f", true, false).unwrap();
    assert_eq!(plan.mode, "direct");
    assert!(plan.direct_command.contains("-P 22"));
    let plan = server_transfer_plan("A", "/a/f", "B", "root", "10.0.0.1", 2222, "/b/f", false, true).unwrap();
    assert_eq!(plan.mode, "relay");
    assert!(server_transfer_plan("A", "/a/f", "B", "root", "h", 22, "/b/f", false, false).is_err());
    assert!(server_transfer_plan("A", " ", "B", "root", "h", 22, "/b/f", true, false).is_err());
    let p = relay_temp_path(&root, "/srv/奇怪 name.txt");
    assert!(p.file_name().unwrap().to_string_lossy().contains("name.txt"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
pub(super) fn resumable_and_durable_branches() {
    // SHA-256 已知向量 + 分块更新
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let mut h = Sha256::new();
    h.update(&vec![7u8; 100_000]);
    h.update(b"tail");
    let mut data = vec![7u8; 100_000];
    data.extend_from_slice(b"tail");
    assert_eq!(h.finalize_hex(), sha256_hex(&data));

    let root = temp_root("resumable");
    let src = root.join("src.bin");
    let data = vec![3u8; 300_000];
    std::fs::write(&src, &data).unwrap();
    assert_eq!(sha256_file(&src).unwrap(), sha256_hex(&data));
    assert!(sha256_file(&root.join("nope")).is_err());

    let identity = SourceIdentity::of_local_file(&src).unwrap();
    assert!(identity.matches(&identity));
    let mut other = identity.clone();
    other.mtime_secs = 0;
    assert!(identity.matches(&other));
    other.size += 1;
    assert!(!identity.matches(&other));
    assert!(SourceIdentity::of_local_file(&root).is_err());
    assert!(verify_scope_note(&identity).contains("SHA-256"));
    let mut size_only = identity.clone();
    size_only.sha256 = String::new();
    assert!(verify_scope_note(&size_only).contains("仅校验文件大小"));

    // 完整拷贝 + 限速器
    let target = root.join("out/dst.bin");
    let mut limiter = BandwidthLimiter::new(50_000_000);
    assert_eq!(limiter.bytes_per_sec(), 50_000_000);
    assert!(limiter.suggested_chunk_size(256 * 1024) > 0);
    let mut progress = Vec::new();
    let outcome = copy_resumable(
        &src,
        &target,
        Some(&mut limiter),
        &|| false,
        &|| false,
        &mut |done, total| progress.push((done, total)),
    )
    .unwrap();
    assert!(matches!(outcome, CopyOutcome::Done { bytes: 300_000, resumed_from: 0, .. }));
    assert_eq!(std::fs::read(&target).unwrap(), data);
    assert!(!progress.is_empty());

    // 暂停（首块后）-> 续传完成
    let target2 = root.join("dst2.bin");
    let calls = std::cell::Cell::new(0);
    let outcome = copy_resumable(
        &src,
        &target2,
        None,
        &|| {
            calls.set(calls.get() + 1);
            calls.get() > 1
        },
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(matches!(outcome, CopyOutcome::Paused { .. }), "{outcome:?}");
    let outcome = copy_resumable(&src, &target2, None, &|| false, &|| false, &mut |_, _| {}).unwrap();
    assert!(matches!(outcome, CopyOutcome::Done { .. }));
    assert_eq!(std::fs::read(&target2).unwrap(), data);

    // 取消清理半成品
    let target3 = root.join("dst3.bin");
    let outcome = copy_resumable(&src, &target3, None, &|| false, &|| true, &mut |_, _| {}).unwrap();
    assert_eq!(outcome, CopyOutcome::Cancelled);
    assert!(!part_path(&target3).exists());

    // 源变化拒绝续传
    let target4 = root.join("dst4.bin");
    let manifest = ResumeManifest {
        source: SourceIdentity { size: 1, mtime_secs: 1, sha256: "x".into() },
        target_path: target4.to_string_lossy().into_owned(),
        confirmed_offset: 1,
        updated_at: 0,
    };
    manifest.save(&target4).unwrap();
    assert!(matches!(
        resume_decision(&target4, &identity),
        ResumeDecision::Rejected(_)
    ));
    assert!(copy_resumable(&src, &target4, None, &|| false, &|| false, &mut |_, _| {}).is_err());
    ResumeManifest::remove(&target4);
    assert!(ResumeManifest::load(&target4).is_none());
    assert_eq!(resume_decision(&target4, &identity), ResumeDecision::Fresh);

    // 半成品多写未确认字节 -> 截断续传；半成品缺失 -> Fresh
    let target5 = root.join("dst5.bin");
    std::fs::write(part_path(&target5), &data[..150_000]).unwrap();
    let manifest = ResumeManifest {
        source: identity.clone(),
        target_path: target5.to_string_lossy().into_owned(),
        confirmed_offset: 100_000,
        updated_at: 0,
    };
    manifest.save(&target5).unwrap();
    assert_eq!(resume_decision(&target5, &identity), ResumeDecision::ResumeFrom(100_000));
    assert_eq!(std::fs::metadata(part_path(&target5)).unwrap().len(), 100_000);
    std::fs::remove_file(part_path(&target5)).unwrap();
    assert_eq!(resume_decision(&target5, &identity), ResumeDecision::Fresh);
    ResumeManifest::remove(&target5);

    // verify_and_replace：大小不对/哈希不对/成功
    let part = root.join("v.part");
    let target6 = root.join("v.bin");
    std::fs::write(&target6, "old").unwrap();
    std::fs::write(&part, "short").unwrap();
    assert!(verify_and_replace(&part, &target6, &identity).is_err());
    std::fs::write(&part, vec![9u8; 300_000]).unwrap();
    assert!(verify_and_replace(&part, &target6, &identity).is_err());
    assert_eq!(std::fs::read(&target6).unwrap(), b"old");
    std::fs::write(&part, &data).unwrap();
    verify_and_replace(&part, &target6, &identity).unwrap();
    assert_eq!(std::fs::read(&target6).unwrap(), data);

    // 重试/并发/控制标签
    let policy = RetryPolicy::default();
    assert!(policy.delay_for(0).is_none());
    assert_eq!(policy.delay_for(1).unwrap().as_millis(), 1000);
    assert_eq!(policy.delay_for(3).unwrap().as_millis(), 4000);
    assert!(policy.delay_for(4).is_none());
    assert_eq!(check_concurrency(4).unwrap(), 4);
    assert!(check_concurrency(0).is_err());
    assert!(check_concurrency(17).is_err());
    assert!(TransferControl::Running.label().contains("进行中"));
    assert!(TransferControl::Paused.label().contains("暂停"));
    assert!(TransferControl::Cancelled.label().contains("取消"));

    // 限速器：不限速/首块立即/可中断
    let mut limiter = BandwidthLimiter::new(0);
    assert_eq!(limiter.throttle(1_000_000), std::time::Duration::ZERO);
    let mut limiter = BandwidthLimiter::new(1_000_000);
    assert_eq!(limiter.throttle(1000), std::time::Duration::ZERO);
    assert!(limiter.throttle_interruptible(1000, &|| true).is_none());
    let mut limiter = BandwidthLimiter::new(1_000_000_000);
    assert!(limiter.throttle_interruptible(10, &|| false).is_some());

    // canonical 路径别名
    std::fs::create_dir_all(root.join("x")).unwrap();
    let plain = canonical_target_key(&root.join("a.bin"));
    assert_eq!(plain, canonical_target_key(&root.join("./a.bin")));
    assert_eq!(plain, canonical_target_key(&root.join("x/../a.bin")));
    assert_ne!(plain, canonical_target_key(&root.join("b.bin")));
    let _ = std::fs::remove_dir_all(&root);
}
