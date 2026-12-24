use super::*;

#[test]
fn overview_parse_full() {
    let out = "LM_OS\nPRETTY_NAME=\"Debian GNU/Linux 12\"\nLinux 6.1.0 x86_64\nLM_HOST\nweb1\nweb1.example.com\nLM_UPTIME\n123456.78 9999.0\nup 1 day, 10 hours\nLM_CPU\nmodel name : Intel Xeon\n4\nLM_MEM\nMemTotal: 16384000 kB\nMemAvailable: 8192000 kB\nSwapTotal: 2097152 kB\nLM_NET\n2: eth0    inet 192.168.1.10/24 brd 192.168.1.255 scope global eth0\nLM_DISK\n/dev/sda1 41943040 20971520 20971520 50% /\nLM_SVC\ndegraded\nnginx.service loaded failed failed A high performance web server\nLM_TZ\nAsia/Shanghai\n2026-12-22 04:00:00 CST +0800";
    let o = parse_overview(out);
    assert_eq!(o.os_name, "Debian GNU/Linux 12");
    assert_eq!(o.kernel, "Linux 6.1.0");
    assert_eq!(o.arch, "x86_64");
    assert_eq!(o.hostname, "web1");
    assert_eq!(o.cpu_cores, 4);
    assert_eq!(o.mem_total_kb, 16384000);
    assert_eq!(o.addresses, vec!["eth0 192.168.1.10/24"]);
    assert_eq!(o.system_state, "degraded");
    assert_eq!(o.failed_units, vec!["nginx.service"]);
    assert_eq!(o.timezone, "Asia/Shanghai");
    assert!(o.notes.is_empty());
}

#[test]
fn ssh_config_preview_conflicts() {
    let text = "Host web\n  HostName 1.2.3.4\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_web\nHost web\n  HostName 5.6.7.8\nHost *.internal\n  User admin\nHost db\n  ProxyJump web\nInclude ~/.ssh/conf.d/*\n";
    let hosts = parse_ssh_config(text, &["db".into()]);
    assert_eq!(hosts.len(), 4);
    assert_eq!(hosts[0].port, 2222);
    assert_eq!(hosts[0].identity_file, "~/.ssh/id_web");
    assert!(hosts[0].conflicts.iter().any(|c| c.contains("重复")));
    assert!(!hosts[2].skip_reason.is_empty());
    assert!(hosts[3].conflicts.iter().any(|c| c.contains("同名")));
    assert!(hosts[3].conflicts.iter().any(|c| c.contains("ProxyJump")));
    assert_eq!(hosts[3].hostname, "db");
}

#[test]
fn systemd_parse_and_commands() {
    let out = "nginx.service loaded active running A web server\n● mysql.service loaded failed failed MySQL\nLM_ENABLED\nnginx.service enabled\nmysql.service disabled\ncron.service enabled";
    let units = parse_systemd_units(out);
    assert_eq!(units.len(), 3);
    assert_eq!(units.iter().find(|u| u.name == "mysql.service").unwrap().active, "failed");
    assert_eq!(units.iter().find(|u| u.name == "cron.service").unwrap().enabled_state, "enabled");
    assert_eq!(systemd_action_command("nginx.service", "restart").unwrap(), "systemctl restart -- 'nginx.service'");
    assert!(systemd_action_command("nginx;rm -rf /", "start").is_err());
    assert!(systemd_action_command("nginx.service", "mask").is_err());
}

#[test]
fn cron_next_runs_and_parse() {
    let from = chrono::NaiveDate::from_ymd_opt(2026, 12, 22)
        .unwrap()
        .and_hms_opt(4, 0, 0)
        .unwrap();
    let runs = cron_next_runs("30 2 * * *", from, 2).unwrap();
    assert_eq!(runs[0].to_string(), "2026-12-23 02:30:00");
    let runs = cron_next_runs("*/15 * * * *", from, 3).unwrap();
    assert_eq!(runs[0].to_string(), "2026-12-22 04:15:00");
    // 日/周或语义：每月 1 号或周一 09:00（2026-12-22 是周二，下一个周一 12-28）
    let runs = cron_next_runs("0 9 1 * 1", from, 1).unwrap();
    assert_eq!(runs[0].to_string(), "2026-12-28 09:00:00");
    assert!(parse_cron_schedule("61 * * * *").is_err());
    assert!(parse_cron_schedule("* * * *").is_err());
    let entries = parse_crontab("# 备份\nPATH=/usr/bin\n0 3 * * * /opt/backup.sh\nbad line\n@reboot /opt/start.sh");
    assert_eq!(entries.len(), 4);
    assert!(entries[0].is_env);
    assert_eq!(entries[0].comment, "备份"); // 注释归属下一行（环境变量行）
    assert!(!entries[2].valid);
    assert!(entries[3].valid);
}

#[test]
fn cron_write_blocks_external_change_shape() {
    let cmd = cron_write_command("0 3 * * * /a.sh", "0 4 * * * /a.sh").unwrap();
    assert!(cmd.contains("LM_CRON_CONFLICT"));
    assert!(cmd.contains("exit 9"));
    assert!(cron_write_command("", "bad").is_err());
    let (removed, added) = line_diff("a\nb", "a\nc");
    assert_eq!(removed, vec!["b"]);
    assert_eq!(added, vec!["c"]);
}

#[test]
fn tmux_distinguishes_detach_kill() {
    assert!(tmux_command("detach", "work", "").unwrap().contains("detach-client"));
    assert!(tmux_command("kill", "work", "").unwrap().contains("kill-session"));
    assert!(tmux_command("create", "work", "htop").unwrap().contains("'htop'"));
    assert!(tmux_command("attach", "a;id", "").is_err());
    let sessions = parse_tmux_sessions("work\t2\t1\tTue Dec 22").unwrap();
    assert!(sessions[0].attached);
    assert!(parse_tmux_sessions("LM_NO_TMUX").is_err());
    assert!(parse_tmux_sessions("no server running on /tmp/tmux").unwrap().is_empty());
}

#[test]
fn diagnostics_parse_and_validate() {
    assert!(dns_command("example.com").unwrap().contains("getent"));
    assert!(dns_command("a;id").is_err());
    assert!(connectivity_command("10.0.0.1", 3306, 5).unwrap().contains("/dev/tcp"));
    assert!(connectivity_command("10.0.0.1", 0, 5).is_err());
    let r = parse_connectivity("LM_CONN_FROM:remote\nLM_CONN_OK ms=12", "10.0.0.1:3306");
    assert!(r.ok && r.latency_ms == Some(12) && r.origin == "remote");
    let items = parse_software("nginx\t1.24\tdpkg\nnode\tv20.0\tPATH");
    assert_eq!(items.len(), 2);
}
