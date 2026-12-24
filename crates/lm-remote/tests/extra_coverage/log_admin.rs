use super::*;

// ---------- log_script ----------

#[test]
pub(super) fn log_script_branches() {
    use lm_remote::log_script::*;
    use std::collections::BTreeMap;
    assert_eq!(log_level("ERROR boom"), "error");
    assert_eq!(log_level("fatal: x"), "error");
    assert_eq!(log_level("panic occurred"), "error");
    assert_eq!(log_level("WARN slow"), "warn");
    assert_eq!(log_level("info ok"), "info");

    assert!(log_tail_command(&[], 10).is_err());
    assert!(log_tail_command(&vec!["/a".into(); 17], 10).is_err());
    assert!(log_tail_command(&[" ".into()], 10).is_err());
    assert!(log_tail_command(&["/a\nb".into()], 10).is_err());
    let cmd = log_tail_command(&["/var/log/a.log".into(), "/var/log/b.log".into()], 0).unwrap();
    assert!(cmd.contains("tail -n 1 -F"));
    let cmd = log_tail_command(&["/var/log/a.log".into()], 99999).unwrap();
    assert!(cmd.contains("tail -n 5000 -F"));
    assert!(log_resume_command("-x", 0, 10).is_err());
    assert!(log_resume_command("/a.log", 0, 10).unwrap().contains("tail -c +1"));

    // parse_log_tail：LM_ 标记行跳过、轮转 gap、默认文件
    let out = "LM_SIZE:1000\nfirst line\nLM_ROTATED\nsecond\nLM_END_SIZE:2000\n==> /var/log/b.log <==\nWARN third\ntail: file truncated\nfourth";
    let lines = parse_log_tail("h1", out, "/var/log/a.log");
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].file, "/var/log/a.log");
    assert!(!lines[1].gap_before.is_empty());
    assert_eq!(lines[2].file, "/var/log/b.log");
    assert_eq!(lines[2].level, "warn");
    assert!(!lines[3].gap_before.is_empty());

    // filter：空关键词、only_errors+关键词、上下文边界
    let all = filter_log_lines(&lines, "", false, 0);
    assert_eq!(all.len(), 4);
    let none = filter_log_lines(&lines, "nomatch", false, 2);
    assert!(none.is_empty());
    let ctx = filter_log_lines(&lines, "third", false, 10);
    assert_eq!(ctx.len(), 4);

    // redact 各形态
    assert_eq!(redact_sensitive("token=abc123 end"), "token=*** end");
    assert_eq!(redact_sensitive("api_key=xyz"), "api_key=***");
    assert!(redact_sensitive("Authorization: Bearer abc.def").contains("Bearer ***"));
    assert!(redact_sensitive("-----BEGIN OPENSSH PRIVATE KEY-----").contains("BEGIN *** PRIVATE KEY"));
    assert_eq!(redact_sensitive("plain text"), "plain text");

    // recorder：record_input 开启、save 文件名清洗、list/cleanup/search 坏行
    let dir = temp_dir("recorder");
    let mut rec = TerminalRecorder::new("my title/with:chars", 0, 0, true);
    assert_eq!((rec.cols, rec.rows), (1, 1));
    rec.record_input("password=hunter2\n");
    rec.record_output("hello world\n");
    assert_eq!(rec.event_count(), 2);
    let cast = rec.to_asciicast();
    assert!(!cast.contains("hunter2"));
    let path = rec.save(&dir).unwrap();
    assert!(path.extension().is_some_and(|e| e == "cast"));
    std::fs::write(dir.join("bad.cast"), "not json\n[bad\n").unwrap();
    std::fs::write(dir.join("note.txt"), "x").unwrap();
    let list = list_recordings(&dir).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].started_at >= list[1].started_at);
    assert_eq!(search_recording(&cast, "hello").len(), 1);
    assert_eq!(search_recording(&cast, "").len(), 2);
    assert!(search_recording("bad\nlines", "x").is_empty());
    assert!(cleanup_recordings(&dir, 0).is_err());
    assert_eq!(cleanup_recordings(&dir.join("nope"), 7).unwrap(), 0);
    assert_eq!(list_recordings(&dir.join("nope")).unwrap().len(), 0);
    // 过期清理：把 mtime 改旧
    let old = dir.join("old.cast");
    std::fs::write(&old, "{}\n").unwrap();
    let past = std::time::SystemTime::now() - Duration::from_secs(30 * 86400);
    let f = std::fs::File::options().write(true).open(&old).unwrap();
    f.set_modified(past).unwrap();
    drop(f);
    assert_eq!(cleanup_recordings(&dir, 7).unwrap(), 1);
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&dir);

    // ScriptLibrary：load 缺失/损坏、upsert 校验、history 上限、remove/categories
    let dir = temp_dir("scripts");
    let path = dir.join("lib.json");
    assert!(ScriptLibrary::load(&path).unwrap().scripts.is_empty());
    std::fs::write(&path, "broken").unwrap();
    assert!(ScriptLibrary::load(&path).is_err());
    let mut lib = ScriptLibrary::default();
    assert!(lib.upsert(ScriptEntry { name: "".into(), content: "x".into(), ..Default::default() }).is_err());
    assert!(lib.upsert(ScriptEntry { name: "n".into(), content: "".into(), ..Default::default() }).is_err());
    for bad_name in ["", "1abc", "a-b", "a b"] {
        let entry = ScriptEntry {
            name: "n".into(),
            content: "echo {{x}}".into(),
            params: vec![ScriptParam { name: bad_name.into(), ..Default::default() }],
            ..Default::default()
        };
        assert!(lib.upsert(entry).is_err(), "{bad_name}");
    }
    let mut entry = lib
        .upsert(ScriptEntry {
            name: "deploy".into(),
            category: "ops".into(),
            content: "echo {{target}} {{secret}} {{unknown}}".into(),
            params: vec![
                ScriptParam { name: "target".into(), default: "web1".into(), ..Default::default() },
                ScriptParam { name: "secret".into(), secret: true, required: true, label: "密钥".into(), ..Default::default() },
            ],
            ..Default::default()
        })
        .unwrap();
    // 内容不变 upsert 不涨版本
    let same = lib.upsert(entry.clone()).unwrap();
    assert_eq!(same.version, 1);
    // 反复改内容冲 history 上限 20
    for i in 0..25 {
        entry.content = format!("echo v{i} {{{{target}}}} {{{{secret}}}} {{{{unknown}}}}");
        entry = lib.upsert(entry).unwrap();
    }
    assert_eq!(entry.history.len(), 20);
    assert!(entry.version >= 25);
    lib.upsert(ScriptEntry {
        name: "other".into(),
        category: "db".into(),
        content: "echo hi".into(),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(lib.categories(), vec!["db", "ops"]);
    lib.save(&path).unwrap();
    let loaded = ScriptLibrary::load(&path).unwrap();
    assert_eq!(loaded.scripts.len(), 2);
    assert!(lib.remove(&entry.id));
    assert!(!lib.remove(&entry.id));

    // render：默认值、必填缺失（label）、未声明占位警告、无闭合占位
    let mut values = BTreeMap::new();
    values.insert("secret".to_string(), "s3cr3t".to_string());
    let (rendered, warnings) = render_script(&entry, &values).unwrap();
    assert!(rendered.contains("'web1'"));
    assert!(rendered.contains("'s3cr3t'"));
    assert_eq!(warnings.len(), 1);
    let err = render_script(&entry, &BTreeMap::new()).unwrap_err();
    assert!(err.to_string().contains("密钥"), "{err}");
    let unclosed = ScriptEntry { content: "echo {{oops".into(), ..Default::default() };
    let (_, warnings) = render_script(&unclosed, &BTreeMap::new()).unwrap();
    assert!(warnings.is_empty());

    // preview：空目标报错、敏感脱敏
    assert!(script_preview(&entry, &values, &[]).is_err());
    let preview = script_preview(&entry, &values, &["web1".into()]).unwrap();
    assert!(!preview["rendered_preview"].as_str().unwrap().contains("s3cr3t"));

    // batch
    assert!(batch_plan(&[], 2).is_empty());
    assert_eq!(batch_plan(&["a".into()], 0).len(), 1);
    let ok = vec![BatchRunResult { host: "a".into(), exit_code: Some(0), status: "ok".into(), ..Default::default() }];
    assert!(!should_stop_batch(&ok, true));
    assert!(!should_stop_batch(&[], true));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- server_admin ----------

#[test]
pub(super) fn server_admin_branches() {
    use lm_remote::server_admin::*;
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    assert!(check_unit_name("nginx.service", "服务").is_ok());
    assert!(check_unit_name("user@1000.service", "服务").is_ok());
    assert!(check_unit_name("", "服务").is_err());
    assert!(check_unit_name("-bad", "服务").is_err());
    assert!(check_unit_name("a b", "服务").is_err());
    assert!(check_unit_name(&"x".repeat(129), "服务").is_err());

    // overview 缺段 notes + NAME 兜底 + ifconfig 行
    let o = parse_overview("");
    assert_eq!(o.notes.len(), 3);
    let o = parse_overview(
        "LM_OS\nNAME=\"Alpine\"\nLinux 6.6.0 aarch64\nLM_HOST\nonlyhost\nLM_NET\ninet 10.0.0.5 netmask 255.0.0.0\nLM_SVC\nrunning\n",
    );
    assert_eq!(o.os_name, "Alpine");
    assert_eq!(o.kernel, "Linux 6.6.0");
    assert_eq!(o.hostname, "onlyhost");
    assert_eq!(o.addresses.len(), 1);
    assert_eq!(o.system_state, "running");

    // ssh config：= 分隔、Match 段、多别名、Port 无效/0、多 IdentityFile
    let text = "Host=web extra\n  HostName=1.2.3.4\n  Port abc\n  IdentityFile ~/.ssh/a\n  IdentityFile ~/.ssh/b\nMatch user bob\n  HostName 9.9.9.9\nHost db\n  Port 0\n";
    let hosts = parse_ssh_config(text, &[]);
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts[0].alias, "web");
    assert_eq!(hosts[0].hostname, "1.2.3.4");
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("多个别名")));
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("Port 值无效")));
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("多个 IdentityFile")));
    assert_eq!(hosts[1].port, 22);
    assert!(parse_ssh_config("", &[]).is_empty());
    assert!(parse_ssh_config("# only comment\n\n", &[]).is_empty());

    // systemd 空输出/命令 clamp
    assert!(parse_systemd_units("").is_empty());
    assert!(systemd_logs_command("nginx.service", 0).unwrap().contains("-n 1"));
    assert!(systemd_logs_command("nginx.service", 99999).unwrap().contains("-n 5000"));
    for action in ["start", "stop", "restart", "reload", "enable", "disable"] {
        assert!(systemd_action_command("a.service", action).is_ok());
    }

    // cron 字段形态与错误
    let s = parse_cron_schedule("*/15 9-17/2 1,15 jan-mar mon-fri").unwrap();
    assert_eq!(s.minutes, vec![0, 15, 30, 45]);
    assert_eq!(s.months, vec![1, 2, 3]);
    assert_eq!(s.dow, vec![1, 2, 3, 4, 5]);
    let s = parse_cron_schedule("0 0 * * 7").unwrap();
    assert_eq!(s.dow, vec![0]);
    for bad in [
        "@reboot", "*/0 * * * *", "5-2 * * * *", "60 * * * *", "* 24 * * *",
        "* * 0 * *", "* * * 13 *", "* * * * 8", "a b c d e", "1,,2 * * * *",
        "* * * * * extra", "",
    ] {
        assert!(parse_cron_schedule(bad).is_err(), "{bad}");
    }
    for alias in ["@yearly", "@annually", "@monthly", "@weekly", "@daily", "@midnight", "@hourly"] {
        assert!(parse_cron_schedule(alias).is_ok(), "{alias}");
    }
    // next runs：闰日、count 0
    let from = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    let runs = cron_next_runs("0 0 29 2 *", from, 1).unwrap();
    assert_eq!(runs[0].to_string(), "2028-02-29 00:00:00");
    assert!(cron_next_runs("* * * * *", from, 0).unwrap().is_empty());
    assert!(cron_next_runs("bad", from, 1).is_err());

    // crontab：环境变量/注释/@daily/缺命令
    let entries = parse_crontab("# c1\nMAILTO=a@b.c\n@daily /opt/daily.sh\n@weekly\n0 3 * * *\n");
    assert_eq!(entries.len(), 4);
    assert!(entries[0].is_env && entries[0].comment == "c1");
    assert!(entries[1].valid);
    assert!(!entries[2].valid);
    assert!(!entries[3].valid);

    // line_diff / cron_write 定界符冲突
    let (removed, added) = line_diff("a\nb\n", "a\nb\n");
    assert!(removed.is_empty() && added.is_empty());
    assert!(cron_write_command("", "0 3 * * * echo LM_CRON_EOF").is_err());
    assert!(cron_write_command("LM_CRON_EOF", "0 3 * * * /a.sh").is_err());

    // tmux
    assert!(parse_tmux_sessions("LM_NO_TMUX").is_err());
    assert!(parse_tmux_sessions("no server running on /tmp/tmux").unwrap().is_empty());
    assert!(parse_tmux_sessions("no sessions").unwrap().is_empty());
    let sessions = parse_tmux_sessions("main\t3\t1\tMon Dec 22\nwork\t1\t0\tTue Dec 23\nbadline").unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].attached && sessions[0].windows == 3);
    assert!(!sessions[1].attached);
    assert!(tmux_command("create", "s1", "").unwrap().contains("new-session -d -s 's1'"));
    assert!(tmux_command("create", "s1", "htop").unwrap().contains("'htop'"));
    assert!(tmux_command("attach", "s1", "").unwrap().contains("attach-session"));
    assert!(tmux_command("detach", "s1", "").unwrap().contains("detach-client"));
    assert!(tmux_command("kill", "s1", "").unwrap().contains("kill-session"));
    assert!(tmux_command("rename", "s1", "s2").unwrap().contains("rename-session"));
    assert!(tmux_command("rename", "s1", "bad name").is_err());
    assert!(tmux_command("bogus", "s1", "").is_err());
    assert!(tmux_command("kill", "bad;name", "").is_err());

    // software/host 校验/connectivity
    assert!(parse_software("").is_empty());
    assert_eq!(parse_software("onlyname\n").len(), 0);
    assert!(dns_command("example.com").is_ok());
    assert!(dns_command("").is_err());
    assert!(dns_command("-bad.com").is_err());
    assert!(dns_command("bad host").is_err());
    assert!(connectivity_command("::1", 80, 0).unwrap().contains("timeout 1"));
    assert!(connectivity_command("h", 80, 999).unwrap().contains("timeout 30"));
    let r = parse_connectivity("LM_CONN_FAIL host=x port=80 timeout=5s", "x:80");
    assert!(!r.ok && r.detail.contains("失败"));
    let r = parse_connectivity("some error output", "x:80");
    assert!(!r.ok && r.detail.contains("some error"));
    let r = parse_connectivity("LM_CONN_OK", "x:80");
    assert!(r.ok && r.latency_ms.is_none());
}

#[test]
pub(super) fn platform_service_branches() {
    use lm_remote::server_admin::*;
    for (platform, label) in [
        (RemotePlatform::LinuxSystemd, "Linux (systemd)"),
        (RemotePlatform::LinuxOpenRc, "Linux (OpenRC)"),
        (RemotePlatform::LinuxSysV, "Linux (SysVinit)"),
        (RemotePlatform::MacOs, "macOS (launchd)"),
        (RemotePlatform::Windows, "Windows (服务)"),
        (RemotePlatform::Unknown, "未知平台"),
    ] {
        assert_eq!(platform.label(), label);
        assert!(!service_list_command(platform).is_empty());
    }
    assert_eq!(parse_platform("Windows_NT"), RemotePlatform::Windows);
    assert_eq!(parse_platform("rc-service=yes"), RemotePlatform::LinuxOpenRc);
    assert_eq!(parse_platform("Linux"), RemotePlatform::LinuxSysV);
    assert_eq!(parse_platform("plan9"), RemotePlatform::Unknown);

    // OpenRC
    let units = parse_service_list(
        RemotePlatform::LinuxOpenRc,
        "Runlevel: default\n sshd [ started ]\n cron [ stopped ]\nntpd\nbad line here!\n",
    );
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[1].active, "inactive");
    // SysV
    let units = parse_service_list(
        RemotePlatform::LinuxSysV,
        " [ + ]  sshd\n [ - ]  cron\n [ ? ]  x11\nnot a service line",
    );
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[2].active, "unknown");
    // macOS
    let units = parse_service_list(
        RemotePlatform::MacOs,
        "PID\tStatus\tLabel\n123\t0\tcom.example.agent\n-\t0\tcom.example.stopped",
    );
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].active, "active");
    assert_eq!(units[1].active, "inactive");
    // Windows
    let units = parse_service_list(
        RemotePlatform::Windows,
        "Spooler|Running|Print Spooler\nW32Time|Stopped|Windows Time\n|Running|bad",
    );
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].description, "Print Spooler");
    assert_eq!(units[1].active, "inactive");

    // service_action_command 五平台全操作
    for platform in [
        RemotePlatform::LinuxSystemd,
        RemotePlatform::LinuxOpenRc,
        RemotePlatform::LinuxSysV,
        RemotePlatform::MacOs,
        RemotePlatform::Windows,
        RemotePlatform::Unknown,
    ] {
        for op in ["start", "stop", "restart", "enable", "disable"] {
            assert!(service_action_command(platform, "nginx", op).is_ok(), "{platform:?} {op}");
        }
        assert!(service_action_command(platform, "nginx", "bogus").is_err());
        assert!(service_action_command(platform, "bad;name", "start").is_err());
    }
    // status：非 systemd 平台有命令；systemd 走 systemd_action_command 不支持 status
    for platform in [
        RemotePlatform::LinuxOpenRc,
        RemotePlatform::LinuxSysV,
        RemotePlatform::MacOs,
        RemotePlatform::Windows,
    ] {
        assert!(service_action_command(platform, "nginx", "status").is_ok(), "{platform:?}");
    }
    assert!(service_action_command(RemotePlatform::LinuxOpenRc, "nginx", "enable")
        .unwrap()
        .contains("rc-update add"));
    assert!(service_action_command(RemotePlatform::Windows, "nginx", "start")
        .unwrap()
        .contains("Start-Service"));
}
