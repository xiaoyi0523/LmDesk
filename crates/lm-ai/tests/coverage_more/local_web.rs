use super::*;

#[tokio::test]
pub(super) async fn local_tools_file_error_paths() {
    let dir = tmp("files");
    let tools = LocalTools::default();
    assert!(LocalTools::handles("bash") && !LocalTools::handles("execute_sql"));
    tools.bind_session("sess-1");
    assert_eq!(tools.session_key(), "sess-1");
    tools.bind_cancel(Arc::new(AtomicBool::new(false)));
    let p = |name: &str| dir.join(name).display().to_string();
    // 参数缺失/类型错误
    for (name, args) in [("read", json!({})), ("write", json!({})), ("edit", json!({"path": p("a")})),
        ("delete", json!({})), ("glob", json!({})), ("grep", json!({})),
        ("mkdir", json!({})), ("move", json!({"from": p("a")})), ("copy", json!({})),
        ("bash", json!({})), ("bashOutput", json!({})), ("killShell", json!({})),
        ("todo_write", json!({})), ("todo_write", json!({"todos": [{"content": "", "status": "pending"}]})),
        ("unknown_tool", json!({}))] {
        assert!(tools.execute(name, &args).await.is_err(), "{name} {args}");
    }
    // write 父目录不存在 / read 目录/不存在/二进制/offset-limit
    assert!(tools.execute("write", &json!({"path": p("no/a.txt"), "content": "x"})).await.is_err());
    assert!(tools.execute("read", &json!({"path": dir.display().to_string()})).await.is_err());
    assert!(tools.execute("read", &json!({"path": p("missing.txt")})).await.is_err());
    std::fs::write(dir.join("bin.dat"), [0u8, 1, 2]).unwrap();
    assert!(tools.execute("read", &json!({"path": p("bin.dat")})).await.is_err());
    std::fs::write(dir.join("a.txt"), "l1\nl2\nl3\nl4\n").unwrap();
    let out = tools.execute("read", &json!({"path": p("a.txt"), "offset": 2, "limit": 2})).await.unwrap();
    assert!(out.content.contains("2\tl2") && out.content.contains("共 4 行"), "{}", out.content);
    let out = tools.execute("read", &json!({"path": p("a.txt"), "offset": 0})).await.unwrap();
    assert!(out.content.contains("1\tl1"));
    // 超长行截断
    std::fs::write(dir.join("big.txt"), "x".repeat(300_000)).unwrap();
    let out = tools.execute("read", &json!({"path": p("big.txt")})).await.unwrap();
    assert!(out.content.contains("截断"));
    // edit 不存在/不唯一
    assert!(tools.execute("edit", &json!({"path": p("a.txt"), "old_text": "zzz", "new_text": "y"})).await.is_err());
    std::fs::write(dir.join("dup.txt"), "same same").unwrap();
    assert!(tools.execute("edit", &json!({"path": p("dup.txt"), "old_text": "same", "new_text": "y"})).await.is_err());
    assert!(tools.execute("edit", &json!({"path": p("missing"), "old_text": "a", "new_text": "b"})).await.is_err());
    // ls 空路径=HOME 只断言不报错结构；ls 不存在报错；排序目录在前
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/z.txt"), "z").unwrap();
    let out = tools.execute("ls", &json!({"path": dir.display().to_string()})).await.unwrap();
    let v: Value = serde_json::from_str(&out.content).unwrap();
    assert_eq!(v["entries"][0]["is_dir"], true);
    assert!(tools.execute("ls", &json!({"path": p("missing")})).await.is_err());
    // mkdir 嵌套/已存在
    assert!(tools.execute("mkdir", &json!({"path": p("x/y/z")})).await.is_ok());
    assert!(tools.execute("mkdir", &json!({"path": p("x/y/z")})).await.is_ok());
    assert!(tools.execute("mkdir", &json!({"path": p("a.txt/sub")})).await.is_err());
    // move/copy 目标存在/源不存在/目录递归/符号链接
    assert!(tools.execute("move", &json!({"from": p("a.txt"), "to": p("dup.txt")})).await.is_err());
    assert!(tools.execute("copy", &json!({"from": p("a.txt"), "to": p("dup.txt")})).await.is_err());
    assert!(tools.execute("copy", &json!({"from": p("missing"), "to": p("new.txt")})).await.is_err());
    let out = tools.execute("copy", &json!({"from": p("sub"), "to": p("sub2")})).await.unwrap();
    assert!(out.content.contains("字节") && dir.join("sub2/z.txt").exists());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("a.txt"), dir.join("link.txt")).unwrap();
        let out = tools.execute("copy", &json!({"from": p("link.txt"), "to": p("link2.txt")})).await.unwrap();
        assert!(out.content.contains("0 字节"));
        // delete 只删链接
        let out = tools.execute("delete", &json!({"path": p("link.txt")})).await.unwrap();
        assert!(out.content.contains("符号链接") && dir.join("a.txt").exists());
        // 敏感链接复制拒绝：链接名敏感
        std::os::unix::fs::symlink(dir.join("a.txt"), dir.join(".env")).unwrap();
        assert!(tools.execute("copy", &json!({"from": p(".env"), "to": p("env-copy")})).await.is_err());
        // FIFO 拒绝 read
        let fifo = dir.join("fifo");
        let _ = std::process::Command::new("mkfifo").arg(&fifo).status();
        if fifo.exists() {
            assert!(tools.execute("read", &json!({"path": p("fifo")})).await.is_err());
        }
    }
    // delete 根/家/不存在/非空目录/递归
    assert!(tools.execute("delete", &json!({"path": "/"})).await.is_err());
    assert!(tools.execute("delete", &json!({"path": "~"})).await.is_err());
    assert!(tools.execute("delete", &json!({"path": p("missing")})).await.is_err());
    assert!(tools.execute("delete", &json!({"path": p("sub")})).await.is_err());
    assert!(tools.execute("delete", &json!({"path": p("sub"), "recursive": true})).await.is_ok());
    // glob 绝对/相对/不存在根/敏感与 .git 跳过
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/config"), "x").unwrap();
    std::fs::write(dir.join("keep.rs"), "fn main() {}").unwrap();
    let out = tools.execute("glob", &json!({"pattern": "*.rs", "path": dir.display().to_string()})).await.unwrap();
    assert!(out.content.contains("keep.rs"), "{}", out.content);
    let abs_pat = format!("{}/**/*.txt", dir.display());
    let out = tools.execute("glob", &json!({"pattern": abs_pat})).await.unwrap();
    assert!(out.content.contains("a.txt"));
    assert!(tools.execute("glob", &json!({"pattern": "*.rs", "path": p("missing")})).await.is_err());
    assert!(glob_match("**/*.rs", "a/b/c.rs") && glob_match("a?c", "abc") && !glob_match("*.rs", "a/b.rs"));
    assert!(glob_match("", "") && !glob_match("a", ""));
    // grep 文件/目录/大小写/不存在/二进制与大文件跳过
    let out = tools.execute("grep", &json!({"pattern": "MAIN", "path": p("keep.rs"), "case_insensitive": true})).await.unwrap();
    assert!(out.content.contains("1 处"), "{}", out.content);
    let out = tools.execute("grep", &json!({"pattern": "l2", "path": dir.display().to_string()})).await.unwrap();
    assert!(out.content.contains("a.txt"));
    assert!(tools.execute("grep", &json!({"pattern": "x", "path": p("missing")})).await.is_err());
    let out = tools.execute("grep", &json!({"pattern": "不存在的词zzz", "path": p("keep.rs")})).await.unwrap();
    assert!(out.content.contains("0 处"));
    // render_chart 三种类型摘要 + todo 空清单
    for (t, word) in [("bar", "柱状"), ("line", "折线"), ("pie", "饼")] {
        let out = tools.execute("render_chart", &json!({"title": "T", "chart_type": t,
            "labels": ["a"], "series": [{"name": "s", "data": [1]}]})).await.unwrap();
        assert!(out.content.contains(word), "{}", out.content);
    }
    let out = tools.execute("todo_write", &json!({"todos": []})).await.unwrap();
    assert!(out.content.contains("0/0"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
pub(super) async fn local_shell_more_paths() {
    let reg = ShellRegistry::new();
    // cwd 不存在
    assert!(reg.spawn("echo x", Some(std::path::Path::new("/no/such/dir-xyz"))).is_err());
    assert!(reg.run_foreground("echo x", Some(std::path::Path::new("/no/such/dir-xyz")), 5).await.is_err());
    // stderr 合并 + 非零 + 无输出
    let (out, code, aborted) = reg.run_foreground("echo out; echo err 1>&2; exit 2", None, 10).await.unwrap();
    assert!(out.contains("out") && out.contains("err") && code == Some(2) && !aborted);
    // 取消前台
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(300)).await; c2.store(true, Ordering::SeqCst); });
    let (_, _, aborted) = reg.run_foreground_cancellable("sleep 30", None, 30, Some(&cancel)).await.unwrap();
    assert!(aborted);
    // kill 不存在/已结束/spill/is_running
    assert!(reg.kill("nope").is_err());
    assert!(!reg.is_running("nope"));
    assert!(reg.spill_path("nope").is_none());
    let id = reg.spawn("echo spill-me", None).unwrap();
    for _ in 0..50 { if !reg.is_running(&id) { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
    assert!(!reg.kill(&id).unwrap());
    let (_, out, running, code, _) = reg.output(&id).unwrap();
    assert!(out.contains("spill-me") && !running && code == Some(0));
    assert!(reg.spill_path(&id).is_some());
    // kill_foreground / kill_active_foreground 无会话
    assert!(!reg.kill_foreground("no-session"));
    assert!(!reg.kill_active_foreground());
    // LocalTools bash 变体：cwd/超时/非零/无输出/后台已结束 kill
    let tools = LocalTools::new(reg.clone());
    let dir = tmp("shell");
    let out = tools.execute("bash", &json!({"command": "pwd", "cwd": dir.display().to_string()})).await.unwrap();
    assert!(out.content.contains(&dir.display().to_string()), "{}", out.content);
    let out = tools.execute("bash", &json!({"command": "true"})).await.unwrap();
    assert!(out.content.contains("无输出"));
    let out = tools.execute("bash", &json!({"command": "exit 7"})).await.unwrap();
    assert!(out.is_error && out.content.contains("退出码 7"));
    let out = tools.execute("bash", &json!({"command": "sleep 30", "timeout_secs": 1})).await.unwrap();
    assert!(out.is_error && out.content.contains("超时"), "{}", out.content);
    assert!(tools.execute("bash", &json!({"command": "echo x", "cwd": "/no/such/dir-xyz"})).await.is_err());
    let out = tools.execute("bash", &json!({"command": "echo done-bg", "run_in_background": true})).await.unwrap();
    let sid = out.card.unwrap()["shell_id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let out = tools.execute("bashOutput", &json!({"shell_id": sid})).await.unwrap();
    assert!(out.content.contains("已结束"), "{}", out.content);
    let out = tools.execute("killShell", &json!({"shell_id": sid})).await.unwrap();
    assert!(out.content.contains("已经结束"));
    assert!(tools.execute("bashOutput", &json!({"shell_id": "nope"})).await.is_err());
    assert!(tools.execute("killShell", &json!({"shell_id": "nope"})).await.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
pub(super) fn file_ledger_more_paths() {
    use lm_ai::file_ledger::*;
    let base = tmp("ledger");
    set_ledger_dir_override(Some(base.join("ledger")));
    assert_eq!(ledger_dir(), base.join("ledger"));
    assert_ne!(hash_bytes(b"a"), hash_bytes(b"b"));
    // 目录快照/撤销/redo
    let d = base.join("tree");
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("sub/f.txt"), "v1").unwrap();
    let mut e = snapshot_before(&d).unwrap();
    assert!(e.existed && e.is_dir);
    std::fs::write(d.join("sub/f.txt"), "v2").unwrap();
    std::fs::write(d.join("extra.txt"), "x").unwrap();
    mark_after(&mut e).unwrap();
    revert(&e.id, false).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("sub/f.txt")).unwrap(), "v1");
    assert!(!d.join("extra.txt").exists());
    // 已撤销再撤销报错；按路径 redo
    assert!(revert(&e.id, false).is_err());
    redo(&d.display().to_string()).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("sub/f.txt")).unwrap(), "v2");
    assert!(redo(&e.id).is_err());
    assert!(revert("no-such-id", false).is_err());
    assert!(redo("no-such-id").is_err());
    // list 含损坏 json 跳过
    std::fs::write(base.join("ledger/broken.json"), "{oops").unwrap();
    std::fs::write(base.join("ledger/note.txt"), "x").unwrap();
    assert!(!list_entries().is_empty());
    // 符号链接快照/撤销
    #[cfg(unix)]
    {
        let target = base.join("target.txt");
        std::fs::write(&target, "t").unwrap();
        let link = base.join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut e = snapshot_before(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        mark_after(&mut e).unwrap();
        revert(&e.id, false).unwrap();
        assert!(link.is_symlink());
    }
    // save_entry 到不可写位置报错（ledger 目录被文件占用）
    set_ledger_dir_override(Some(base.join("target.txt")));
    let entry = LedgerEntry { id: "x".into(), path: "/tmp/x".into(), existed: false,
        is_dir: false, mode: None, mtime_ms: 0, before_hash: String::new(),
        after_hash: String::new(), backup: String::new(), redo_backup: String::new(),
        entry_type: String::new(), link_target: String::new(),
        redo_entry_type: String::new(), redo_link_target: String::new(),
        redo_hash: String::new(), created_at: 0, state: "applied".into() };
    assert!(save_entry(&entry).is_err());
    assert!(snapshot_before(&base.join("target.txt")).is_err());
    set_ledger_dir_override(None);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
pub(super) fn web_risk_and_parse_edges() {
    assert_eq!(decode_entities("&amp;&lt;&gt;&quot;&#39;&apos;&nbsp;"), "&<>\"'' ");
    assert!(html_to_text("<style>.x{}</style>正文<script>evil").contains("正文"));
    assert!(!html_to_text("<script>evil").contains("evil"));
    assert_eq!(html_to_text(""), "");
    assert!(html_to_text("<div>a</div><br>b<table><tr><td>c</td></tr></table>").contains('c'));
    assert!(parse_ddg_lite("", 8).is_empty());
    assert!(parse_ddg_lite("<a class='result-link'>无链接</a>", 8).is_empty());
    let ddg = "<a href=\"//example.com/x\" class='result-link'>标题</a><td class='result-snippet'>摘要</td>";
    let r = parse_ddg_lite(ddg, 1);
    assert_eq!(r[0]["url"], "https://example.com/x");
    // IP 解析变体
    for (host, expect) in [("127.0.0.1", "127.0.0.1"), ("2130706433", "127.0.0.1"),
        ("0x7f000001", "127.0.0.1"), ("0177.0.0.1", "127.0.0.1"), ("0x7f.0.0.1", "127.0.0.1"),
        ("[::1]", "::1"), ("8.8.8.8", "8.8.8.8")] {
        assert_eq!(parse_ip_loose(host).unwrap().to_string(), expect, "{host}");
    }
    for host in ["example.com", "999.1.1.1", "1.2.3", "4294967296", "", "0xzz"] {
        assert!(parse_ip_loose(host).is_none(), "{host}");
    }
    for ip in ["10.0.0.1", "172.16.0.1", "192.168.0.1", "127.0.0.1", "169.254.1.1",
        "0.0.0.0", "255.255.255.255", "100.64.0.1", "::1", "::", "fd00::1", "fe80::1"] {
        assert!(ip_is_private(&ip.parse().unwrap()), "{ip}");
    }
    for ip in ["8.8.8.8", "100.128.0.1", "2606:4700:4700::1111"] {
        assert!(!ip_is_private(&ip.parse().unwrap()), "{ip}");
    }
    for url in ["http://169.254.169.254/", "http://169.254.170.2/", "http://100.100.100.200/",
        "http://metadata.google.internal/", "http://metadata/", "ftp://example.com/",
        "example.com", "http://user:pass@example.com/", "http://[::1", "http:///path",
        "http://example.com:99999/"] {
        assert!(matches!(fetch_url_risk(url), FetchRisk::Block(_)), "{url} {:?}", fetch_url_risk(url));
    }
    for url in ["http://localhost:8080/", "http://printer.local/", "http://10.0.0.5/",
        "http://[::1]:8080/", "http://2130706433/"] {
        assert!(matches!(fetch_url_risk(url), FetchRisk::Private(_)), "{url}");
    }
    assert_eq!(fetch_url_risk("https://example.com/path?q=1"), FetchRisk::Public);
    assert_eq!(fetch_url_risk("https://8.8.8.8/"), FetchRisk::Public);
    // resolved: localhost 字面已 Private；不存在域名按 Public（执行阶段再拦）
    assert!(matches!(fetch_url_risk_resolved("http://localhost/"), FetchRisk::Private(_)));
    assert!(matches!(fetch_url_risk_resolved("http://169.254.169.254/"), FetchRisk::Block(_)));
}
