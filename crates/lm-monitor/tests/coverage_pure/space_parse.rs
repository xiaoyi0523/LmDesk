use super::*;

// ---------- space ----------

#[test]
pub(super) fn space_store_branches() {
    let mut store = SpaceStore::default();
    assert!(store.add_project(Project { id: "p1".into(), name: " ".into(), created_at_ms: 0 }).is_err());
    store.add_project(Project { id: "p1".into(), name: "项目一".into(), created_at_ms: 1 }).unwrap();
    assert!(store.add_project(Project { id: "p1".into(), name: "重".into(), created_at_ms: 0 }).is_err());
    store.add_project(Project { id: "p2".into(), name: "项目二".into(), created_at_ms: 0 }).unwrap();

    let link = |pid: &str, aid: &str, env: &str, role: &str| ProjectRef {
        project_id: pid.into(),
        asset_id: aid.into(),
        env: env.into(),
        role: role.into(),
    };
    assert!(store.link_asset(link("nope", "a1", "生产", "主库")).is_err());
    store.link_asset(link("p1", "a1", "生产", "主库")).unwrap();
    store.link_asset(link("p1", "a1", "生产", "从库")).unwrap(); // 同项目同环境更新角色
    assert_eq!(store.refs.len(), 1);
    assert_eq!(store.refs[0].role, "从库");
    store.link_asset(link("p1", "a1", "测试", "主库")).unwrap();
    store.link_asset(link("p2", "a1", "生产", "主库")).unwrap(); // 多项目引用同一连接
    store.link_asset(link("p1", "gone", "生产", "")).unwrap();
    store.link_asset(link("p1", "a2", "生产", "")).unwrap();

    let assets = vec![
        AssetSummary {
            id: "a1".into(),
            name: "订单库".into(),
            kind: "mysql".into(),
            host: Some("db1".into()),
            port: Some(3306),
            database: Some("app".into()),
        },
        AssetSummary { id: "a2".into(), name: "本地终端".into(), kind: "local_terminal".into(), ..Default::default() },
    ];
    let resolved = store.resolve_refs("p1", &assets);
    assert_eq!(resolved.len(), 4);
    assert!(resolved.iter().any(|r| r.target_label == "mysql://db1:3306/app"));
    assert!(resolved.iter().any(|r| r.target_label.contains("本地终端")));
    assert!(resolved.iter().any(|r| r.asset.is_none() && r.target_label.contains("已删除")));
    assert!(store.resolve_refs("nope", &assets).is_empty());

    store.unlink_asset("p1", "a1", "测试");
    assert_eq!(store.refs.len(), 4);

    // 会话恢复
    assert!(store.restore_plan("p1", &assets).is_none());
    store.save_session(SavedSession {
        project_id: "p1".into(),
        tabs: vec![
            SavedTab { id: "t1".into(), kind: "sql".into(), title: "查询".into(), asset_id: "a1".into(), sql_draft: "select".into(), filter: "".into() },
            SavedTab { id: "t2".into(), kind: "terminal".into(), title: "终端".into(), asset_id: "gone".into(), ..Default::default() },
            SavedTab { id: "t3".into(), kind: "monitor".into(), title: "监控".into(), asset_id: "".into(), ..Default::default() },
        ],
        active_tab_id: "t1".into(),
        terminal_layout: "{}".into(),
        saved_at_ms: 1,
    });
    let plan = store.restore_plan("p1", &assets).unwrap();
    assert!(plan.tabs.iter().all(|t| !t.auto_run));
    assert!(plan.tabs[0].reconnect_available);
    assert!(!plan.tabs[1].reconnect_available);
    assert!(plan.tabs[2].reconnect_available);

    // 关联与跳转（容器关联在数据库关联之前也要补齐）
    let rel = |kind: RelationKind, from: &str, to: &str| Relation {
        kind,
        from_id: from.into(),
        to_id: to.into(),
        note: "".into(),
    };
    store.add_relation(rel(RelationKind::ContainerService, "c1", "host1"));
    store.add_relation(rel(RelationKind::DatabaseHost, "db1", "host1"));
    store.add_relation(rel(RelationKind::DatabaseHost, "db1", "host1")); // 去重
    store.add_relation(rel(RelationKind::ContainerService, "c2", "db1"));
    store.add_relation(rel(RelationKind::BackupTarget, "db1", "nas"));
    store.add_relation(rel(RelationKind::DatabaseHost, "other", "host2"));
    assert_eq!(store.relations.len(), 5);
    let jump = store.jump_from_slow_query("db1", 10_000, 5_000);
    assert_eq!(jump.host_asset_ids, vec!["host1"]);
    assert_eq!(jump.container_ids, vec!["c1", "c2"]);
    assert_eq!((jump.window_from_ms, jump.window_to_ms), (5_000, 15_000));
    let jump2 = store.jump_from_slow_query("none", 100, -50);
    assert!(jump2.host_asset_ids.is_empty() && jump2.window_from_ms == 100);

    // 收藏与搜索
    assert!(store.toggle_favorite("i2"));
    assert!(!store.toggle_favorite("i2"));
    assert!(store.toggle_favorite("i2"));
    let sitem = |id: &str, title: &str, pid: &str, env: &str, kw: &str| SearchItem {
        id: id.into(),
        kind: SearchKind::Connection,
        title: title.into(),
        project_id: pid.into(),
        project_name: "项目一".into(),
        env: env.into(),
        asset_id: "a1".into(),
        keywords: kw.into(),
    };
    let items = vec![
        sitem("i1", "订单库", "p1", "生产", ""),
        sitem("i2", "订单库从库", "p1", "生产", ""),
        sitem("i3", "用户订单表", "p1", "测试", "orders"),
        sitem("i4", "缓存", "p2", "生产", "订单"),
        sitem("i5", "无关", "p1", "开发", ""),
    ];
    let hits = store.search(&items, "订单库", None);
    assert_eq!(hits[0].item.id, "i1"); // 精确命中最高
    assert!(hits.iter().any(|h| h.item.id == "i2" && h.favorite));
    let hits = store.search(&items, "orders", Some("p1"));
    assert_eq!(hits.len(), 1);
    assert_eq!(store.search(&items, "生产", Some("p1")).len(), 2); // env 命中
    assert_eq!(store.search(&items, "  ", None).len(), 5); // 空查询全列
    assert!(store.search(&items, "不存在的词", None).is_empty());
    assert_eq!(store.search(&items, "缓存", Some("p1")).len(), 0); // 项目过滤

    // 删项目只移除关联与会话
    store.delete_project("p1");
    assert_eq!(store.projects.len(), 1);
    assert!(store.refs.iter().all(|r| r.project_id == "p2"));
    assert!(store.restore_plan("p1", &assets).is_none());
    store.delete_project("nope"); // 不存在不报错
}

// ---------- parse / model / aggregate ----------

#[test]
pub(super) fn parse_branches() {
    assert_eq!(split_addr_port("[::1]:22"), ("::1".into(), Some(22)));
    assert_eq!(split_addr_port("[::1]"), ("[::1]".into(), None));
    assert_eq!(split_addr_port("*:22"), ("*".into(), Some(22)));
    assert_eq!(split_addr_port("127.0.0.1:*"), ("127.0.0.1".into(), None));
    assert_eq!(split_addr_port("127.0.0.1.22"), ("127.0.0.1".into(), Some(22)));
    assert_eq!(split_addr_port("::1"), ("::1".into(), None));
    assert_eq!(split_addr_port("host"), ("host".into(), None));
    assert_eq!(split_addr_port("host:abc"), ("host:abc".into(), None));
    assert_eq!(split_addr_port(" 10.0.0.1:80 "), ("10.0.0.1".into(), Some(80)));

    let ss = "Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n\
        tcp ESTAB 0 0 10.0.0.1:22 10.0.0.2:5000 users:((\"sshd\",pid=123,fd=3))\n\
        udp UNCONN 0 0 *:53 *:*\n\
        tcp LISTEN 0 128 [::]:80\n\
        raw UNCONN 0 0 0.0.0.0:1 0.0.0.0:*\n\
        bogus ESTAB 0 0 1.1.1.1:1 2.2.2.2:2\n\
        short line\n";
    let conns = parse_ss(ss);
    assert_eq!(conns.len(), 4);
    assert_eq!(conns[0].pid, Some(123));
    assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
    assert_eq!(conns[1].remote_port, None);
    assert_eq!(conns[2].remote_addr, None);
    assert_eq!(conns[2].local_port, 80);

    let lsof = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n\
        sshd 123 root 3u IPv4 0x1 0t0 TCP *:22 (LISTEN)\n\
        app 456 u 4u IPv6 0x2 0t0 TCP [::1]:8080->[::1]:9000 (ESTABLISHED)\n\
        named 7 u 5u IPv4 0x3 0t0 UDP *:53\n\
        app 8 u 6u IPv4 0x4 0t0 TCP 1.2.3.4:80\n\
        weird 9 u 7u IPv4 0x5 0t0 SCTP *:9 (LISTEN)\n\
        short\n";
    let conns = parse_lsof_connections(lsof);
    assert_eq!(conns.len(), 4);
    assert_eq!(conns[0].state, "LISTEN");
    assert_eq!(conns[1].protocol, "tcp6");
    assert_eq!(conns[1].remote_port, Some(9000));
    assert_eq!(conns[2].state, "UNCONN");
    assert_eq!(conns[3].state, "");

    let netstat = "Active Internet connections\n\
        tcp 0 0 10.0.0.1:22 10.0.0.2:5000 ESTABLISHED 123/sshd\n\
        tcp6 0 0 :::80 :::* LISTEN -\n\
        TCP 10.0.0.1:443 10.0.0.9:6000 TIME_WAIT 456\n\
        UDP 0.0.0.0:53 *:* 789\n\
        UDP [::]:53 [::]:* 790\n\
        bogus a b c d\n\
        tcp x\n";
    let conns = parse_netstat(netstat);
    assert_eq!(conns.len(), 5, "{conns:?}");
    assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
    assert_eq!(conns[1].pid, None);
    assert_eq!(conns[2].state, "TIME_WAIT");
    assert_eq!(conns[3].state, "UNCONN");
    assert_eq!(conns[3].pid, Some(789));

    let gpus = parse_nvidia_smi(
        "NVIDIA RTX 4090, 55, 8000, 24564, 65, 320.5\n\
         Tesla, [N/A], [N/A], [N/A], [N/A], [N/A]\n\
         short, line\n\
         , 1, 2, 3, 4, 5\n",
    );
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].memory_used_bytes, Some(8000 * 1024 * 1024));
    assert_eq!(gpus[1].usage_percent, None);

    assert!(parse_smartctl_json("/dev/sda", "not json").is_none());
    let nvme = parse_smartctl_json(
        "/dev/nvme0",
        r#"{"model_name":"SSD","serial_number":"S1","smart_status":{"passed":true},
            "nvme_smart_health_information_log":{"percentage_used":12,"available_spare":98,
            "media_errors":0,"temperature":41,"power_on_hours":1000}}"#,
    )
    .unwrap();
    assert_eq!(nvme.device, "/dev/nvme0");
    assert_eq!(nvme.temperature_celsius, Some(41.0));
    assert_eq!(nvme.power_on_hours, Some(1000));
    assert_eq!(nvme.percentage_used, Some(12));
    let ata = parse_smartctl_json(
        "/dev/sdb",
        r#"{"device":{"name":"/dev/sdb"},"temperature":{"current":35},
            "power_on_time":{"hours":5000},
            "ata_smart_attributes":{"table":[
              {"id":5,"raw":{"value":2}},{"id":187,"raw":{"value":1}},
              {"id":197,"raw":{"value":3}},{"id":198,"raw":{"value":4}},
              {"id":9,"raw":{"value":99}}]}}"#,
    )
    .unwrap();
    assert_eq!(
        (ata.reallocated_sectors, ata.reported_uncorrectable, ata.pending_sectors, ata.offline_uncorrectable),
        (Some(2), Some(1), Some(3), Some(4))
    );
    assert_eq!(parse_smartctl_scan("bad").len(), 0);
    assert_eq!(parse_smartctl_scan("{}").len(), 0);
    let devs = parse_smartctl_scan(
        r#"{"devices":[{"name":"/dev/sda","type":"sat"},{"name":"/dev/nvme0"},{"type":"x"}]}"#,
    );
    assert_eq!(devs, vec![("/dev/sda".into(), Some("sat".into())), ("/dev/nvme0".into(), None)]);

    let holders = parse_lsof_holders(
        "p123\ncsshd\nu0\nf3\na r\nf4\naw\nn/path\np0\ncghost\np456\ncapp\n",
    );
    assert_eq!(holders.len(), 2);
    assert_eq!(holders[0].fd.as_deref(), Some("3")); // 保留首个 fd
    assert_eq!(holders[0].access.as_deref(), Some(" r"));
    assert_eq!(holders[0].user.as_deref(), Some("0"));
    assert!(parse_lsof_holders("").is_empty());
    assert!(parse_lsof_holders("cnope\nu1\n").is_empty()); // 无 p 开头

    let f = parse_fuser("/data/file: 1234 5678c 1234 0 abc\nno colon here\n/other: 99f\n");
    assert_eq!(f.iter().map(|h| h.pid).collect::<Vec<_>>(), vec![1234, 5678, 99]);
}

#[test]
pub(super) fn model_aggregate_branches() {
    assert_eq!(percent(0, 0), 0.0);
    assert_eq!(percent(50, 100), 50.0);
    assert_eq!(percent(200, 100), 100.0);
    assert_eq!(heat_level(95.0, 70.0, 90.0), "critical");
    assert_eq!(heat_level(70.0, 70.0, 90.0), "high");
    assert_eq!(heat_level(10.0, 70.0, 90.0), "normal");
    for (s, want) in [
        ("memory", ProcessSort::Memory),
        (" MEM ", ProcessSort::Memory),
        ("disk_read", ProcessSort::DiskRead),
        ("read", ProcessSort::DiskRead),
        ("disk_write", ProcessSort::DiskWrite),
        ("write", ProcessSort::DiskWrite),
        ("name", ProcessSort::Name),
        ("pid", ProcessSort::Pid),
        ("cpu", ProcessSort::Cpu),
        ("bogus", ProcessSort::Cpu),
    ] {
        assert_eq!(ProcessSort::parse(s), want, "{s}");
    }
    assert!(Support::default().supported);
    assert!(now_ms() > 0);
    // serde 往返 + skip_serializing_if
    let s = serde_json::to_string(&Support::yes()).unwrap();
    assert!(!s.contains("reason"));
    let back: Support = serde_json::from_str(&s).unwrap();
    assert!(back.supported);

    let entry = |id: &str, online: bool, cpu: Option<f64>, mem: Option<f64>| OverviewEntry {
        source_id: id.into(),
        name: id.into(),
        kind: "ssh".into(),
        online,
        cpu_percent: cpu,
        memory_percent: mem,
        net_rx_bytes_per_sec: Some(10.0),
        net_tx_bytes_per_sec: Some(5.0),
        ..Default::default()
    };
    let sum = summarize(&[]);
    assert_eq!(sum.total, 0);
    assert!(sum.avg_cpu_percent.is_none() && sum.max_cpu_source_id.is_none());
    let sum = summarize(&[
        entry("a", true, Some(80.0), Some(60.0)),
        entry("b", true, Some(40.0), None),
        entry("c", false, Some(100.0), Some(100.0)),
        entry("d", true, None, None),
    ]);
    assert_eq!((sum.total, sum.online, sum.offline), (4, 3, 1));
    assert_eq!(sum.avg_cpu_percent, Some(60.0));
    assert_eq!(sum.max_cpu_source_id.as_deref(), Some("a"));
    assert_eq!(sum.max_memory_percent, Some(60.0));
    assert_eq!(sum.total_net_rx_bytes_per_sec, 30.0);
    let ov = overview(vec![entry("a", true, Some(1.0), Some(2.0))]);
    assert_eq!(ov.entries.len(), 1);
    assert!(ov.sampled_at_ms > 0);

    let mut sample = LocalSample::default();
    sample.cpu_usage_percent = 33.4;
    sample.memory.used_percent = 55.6;
    sample.memory.used_bytes = 2 * 1073741824;
    sample.memory.total_bytes = 4 * 1073741824;
    sample.cpu_cores = vec![CpuCore::default(), CpuCore::default()];
    sample.net_rx_bytes_per_sec = 2048.0;
    sample.sampled_at_ms = 42;
    let tray = tray_metrics(&sample);
    assert!(tray.text.contains("CPU 33%"));
    assert!(tray.tooltip.contains("2 核"));
    assert_eq!(tray.sampled_at_ms, 42);
}

#[test]
pub(super) fn disk_knowledge_all_rules() {
    let cases: &[(&str, &str)] = &[
        ("C:\\pagefile.sys", "forbidden"),
        ("C:\\hiberfil.sys", "forbidden"),
        ("/System Volume Information/x", "forbidden"),
        ("/.Spotlight-V100/x", "forbidden"),
        ("C:\\Windows\\WinSxS\\x", "forbidden"),
        ("C:\\Windows\\System32\\x.dll", "forbidden"),
        ("/usr/bin/ls", "forbidden"),
        ("/etc/hosts", "forbidden"),
        ("/var/lib/docker/volumes/v/_data", "forbidden"),
        ("/var/lib/containerd/x", "forbidden"),
        ("/var/lib/postgresql/data", "forbidden"),
        ("/data/db/collection-1.wt", "forbidden"),
        ("/home/u/docker.raw", "caution"),
        ("/home/u/.docker/config.json", "caution"),
        ("/srv/docker/compose.yml", "caution"),
        ("/vm/win.vhdx", "caution"),
        ("/backup.backupdb/x", "caution"),
        ("C:\\Windows.old", "caution"),
        ("/home/u/db.sql", "caution"),
        ("/home/u/backups/x.bin", "caution"),
        ("/home/u/.config/google-chrome/Default/Cache/x", "safe"),
        ("/home/u/.config/google-chrome/Default/Bookmarks", "caution"),
        ("/home/u/.mozilla/firefox/p/Cache2/x", "safe"),
        ("/Users/u/Library/Safari/History.db", "caution"), // 浏览器优先于 .db
        ("/home/u/proj/node_modules/x", "safe"),
        ("/Users/u/Library/Developer/Xcode/DerivedData/x", "safe"),
        ("/home/u/.gradle/caches/x", "safe"),
        ("/home/u/proj/target/debug/app", "safe"),
        ("/home/u/proj/target", "safe"),
        ("/home/u/.cargo/registry/cache/x", "safe"),
        ("/home/u/.npm/_cacache/x", "safe"),
        ("/home/u/.cache/pip/x", "safe"),
        ("/home/u/proj/__pycache__/x.pyc", "safe"),
        ("/Users/u/Library/Developer/CoreSimulator/Devices/x", "caution"),
        ("/home/u/proj/Pods/x", "caution"),
        ("/home/u/proj/.venv/x", "caution"),
        ("/home/u/proj/dist/x.js", "caution"),
        ("/home/u/proj/.git/objects/x", "caution"),
        ("C:\\Windows\\SoftwareDistribution\\Download\\x", "safe"),
        ("/var/cache/apt/archives/x.deb", "safe"),
        ("/Users/u/Library/Caches/x", "safe"),
        ("/home/u/.cache/fontconfig/x", "safe"),
        ("/var/log/syslog", "safe"),
        ("/home/u/app.log.1", "safe"),
        ("/home/u/logs/x.txt", "safe"),
        ("/home/u/crashpad/x", "safe"),
        ("/home/u/core.1234", "safe"),
        ("/home/u/.Trash/x", "safe"),
        ("/home/u/.local/share/Trash/files/x", "safe"),
        ("/tmp/x.bin", "safe"),
        ("/home/u/Downloads/x.crdownload", "safe"),
        ("/home/u/setup.exe", "caution"),
        ("/home/u/archive.tar.gz", "caution"),
        ("/home/u/Downloads/readme.txt", "caution"),
        ("/home/u/movie.mkv", "caution"),
        ("/home/u/photo.heic", "caution"),
        ("/home/u/app.sqlite", "caution"),
        ("/Users/u/Library/Application Support/App/x", "caution"),
        ("/home/u/Documents/report.docx", "caution"),
        ("/home/u/Desktop/x.txt", "caution"),
        ("/home/u/app/cache/x.bin", "safe"),
        ("/home/u/whatever.xyz", "unknown"),
        ("", "unknown"),
    ];
    for (path, level) in cases {
        let k = identify(path);
        assert_eq!(k.level, *level, "{path} -> {} {}", k.category, k.title);
        assert!(!k.what.is_empty() && !k.advice.is_empty());
    }
    // 浏览器来源名
    assert_eq!(identify("/x/microsoft/edge/Default/Cache/y").source, "Edge");
    assert_eq!(identify("/x/firefox/p/y").source, "Firefox");
    assert_eq!(identify("/x/safari/y").source, "Safari");
}
