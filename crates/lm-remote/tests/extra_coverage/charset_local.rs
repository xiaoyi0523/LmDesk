use super::*;

// ---------- charset ----------

#[test]
pub(super) fn charset_branches() {
    assert_eq!(CHARSET_NAMES.len(), 6);
    for (raw, want) in [
        ("utf-8", Charset::Utf8), ("UTF8", Charset::Utf8), ("auto", Charset::Utf8),
        ("自动", Charset::Utf8), ("gbk", Charset::Gbk), ("gb2312", Charset::Gb2312),
        ("euc-cn", Charset::Gb2312), ("gb18030", Charset::Gb18030),
        ("iso-8859-1", Charset::Iso8859_1), ("latin-1", Charset::Iso8859_1),
        ("ascii", Charset::Ascii), ("us-ascii", Charset::Ascii),
    ] {
        assert_eq!(Charset::parse(raw), Some(want), "{raw}");
        assert_eq!(Charset::parse(want.name()), Some(want));
    }
    assert_eq!(Charset::parse("shift_jis"), None);

    // 全编码往返 + 不可表示替换
    for cs in [Charset::Utf8, Charset::Gbk, Charset::Gb2312, Charset::Gb18030] {
        let bytes = cs.encode("中文 abc");
        assert_eq!(cs.decode(&bytes), "中文 abc", "{cs:?}");
        let mut dec = cs.decoder();
        assert_eq!(dec.charset(), cs);
        let mut out = String::new();
        for b in &bytes {
            out.push_str(&dec.decode_chunk(&[*b]));
        }
        out.push_str(&dec.finish());
        assert_eq!(out, "中文 abc", "{cs:?}");
    }
    assert_eq!(Charset::Utf8.encode("😀"), "😀".as_bytes());
    assert_eq!(Charset::Gbk.encode("😀"), b"?");
    assert_eq!(Charset::Iso8859_1.encode("é中"), vec![0xE9, b'?']);
    assert_eq!(Charset::Ascii.encode("é"), b"?");
    assert_eq!(Charset::Iso8859_1.decode(&[0xE9]), "é");
    assert_eq!(Charset::Ascii.decode(&[0xE9]), "\u{FFFD}");
    // 残缺 UTF-8 finish 出替换符
    let mut dec = Charset::Utf8.decoder();
    let _ = dec.decode_chunk(&[0xE4, 0xB8]);
    assert!(dec.finish().contains('\u{FFFD}'));
}

// ---------- local_terminal ----------

#[test]
pub(super) fn local_terminal_branches() {
    use lm_remote::local_terminal::*;
    // split_shell_command 引号/转义
    assert_eq!(split_shell_command("'/opt/my shell/sh' -l"), vec!["/opt/my shell/sh", "-l"]);
    assert_eq!(split_shell_command("/bin/sh -c \"echo a b\""), vec!["/bin/sh", "-c", "echo a b"]);
    assert_eq!(split_shell_command(""), Vec::<String>::new());
    assert_eq!(split_shell_command("''"), vec![""]);
    #[cfg(not(windows))]
    {
        assert_eq!(split_shell_command("/opt/my\\ shell/sh"), vec!["/opt/my shell/sh"]);
        assert_eq!(split_shell_command("\"a\\\"b\""), vec!["a\"b"]);
    }
    // shell_program_exists
    assert!(shell_program_exists("/bin/sh"));
    assert!(!shell_program_exists("/no/such/shell"));
    assert!(shell_program_exists("sh"));
    assert!(!shell_program_exists("lm-no-such-cmd-xyz"));
    // from_extra 顶层/cwd 别名/空白过滤
    let p = LocalTerminalParams::from_extra(
        &serde_json::json!({"cwd": "/tmp", "init_commands": "echo x"}),
        90,
        30,
    );
    assert_eq!(p.work_dir.as_deref(), Some("/tmp"));
    assert_eq!(p.init_commands.as_deref(), Some("echo x"));
    let p = LocalTerminalParams::from_extra(&serde_json::json!({}), 80, 24);
    assert!(p.shell.is_none() && p.work_dir.is_none());
    // home/default_shell/expand
    let _ = home_dir();
    assert!(!default_shell().is_empty());
    assert_eq!(expand_home("/abs"), std::path::PathBuf::from("/abs"));
    assert_eq!(expand_home("relative/path"), std::path::PathBuf::from("relative/path"));
    // resolve_work_dir 文件非目录/不存在
    let dir = temp_dir("local-term");
    let file = dir.join("f.txt");
    std::fs::write(&file, "x").unwrap();
    assert!(resolve_work_dir(Some(&file.to_string_lossy())).is_err());
    assert!(resolve_work_dir(Some("/no/such/dir-xyz")).is_err());
    assert_eq!(resolve_work_dir(Some(&dir.to_string_lossy())).unwrap(), dir);
    // validate 空 shell 配置（引号空串）
    let params = LocalTerminalParams { shell: Some("''".into()), ..Default::default() };
    assert!(validate_local_terminal(&params).is_err());
    let params = LocalTerminalParams {
        shell: Some("/bin/sh".into()),
        work_dir: Some(dir.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let (program, wd) = validate_local_terminal(&params).unwrap();
    assert_eq!(program, "/bin/sh");
    assert_eq!(wd, dir);
    // open_dir_in_file_manager 校验（不真开：只测错误路径）
    assert!(open_dir_in_file_manager(&file).is_err());
    assert!(open_dir_in_file_manager(std::path::Path::new("/no/such/dir-xyz")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
pub(super) fn local_terminal_spawn_branches() {
    use lm_remote::local_terminal::*;
    let dir = temp_dir("local-term-spawn");
    // 初始命令多行含空行 + take_reader 二次 None + try_wait/kill 重复
    let params = LocalTerminalParams {
        shell: Some("/bin/sh".into()),
        work_dir: Some(dir.to_string_lossy().into_owned()),
        init_commands: Some("\n\necho lm-multi-init\r\n\n".into()),
        cols: 80,
        rows: 24,
    };
    let session = LocalTerminalSession::spawn(&params).unwrap();
    assert_eq!(session.shell(), "/bin/sh");
    assert_eq!(session.work_dir(), dir.as_path());
    assert!(session.pid().is_some());
    let mut reader = session.take_reader().unwrap();
    assert!(session.take_reader().is_none());
    session.resize(0, 0).unwrap();
    // 读到初始命令输出
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut out = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline && !out.contains("lm-multi-init") {
        if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) {
            out.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    assert!(out.contains("lm-multi-init"), "{out:?}");
    assert!(session.try_wait().is_none());
    session.write(b"exit 7\r").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while session.try_wait().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(session.try_wait(), Some(7));
    session.kill();
    session.kill();
    drop(session);

    // spawn 校验失败
    let params = LocalTerminalParams { shell: Some("/no/such/shell".into()), ..Default::default() };
    assert!(LocalTerminalSession::spawn(&params).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
