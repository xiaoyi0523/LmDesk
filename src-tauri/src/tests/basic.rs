use super::*;

#[test]
fn friendly_translates_common_errors() {
    let msg = friendly("连接失败: Connection refused (os error 111)");
    assert!(msg.starts_with("连接被拒绝"), "{msg}");
    assert!(msg.contains("原始错误"), "{msg}");
    assert!(friendly("operation timed out").starts_with("连接或请求超时"));
    assert!(friendly("No such file or directory").starts_with("文件或目录不存在"));
    assert!(friendly("Permission denied (publickey)").starts_with("权限不足"));
    assert!(friendly("password authentication failed for user").starts_with("认证失败"));
    assert!(friendly("failed to lookup address information").starts_with("域名解析失败"));
    assert!(friendly("connection reset by peer").starts_with("连接被中断"));
    // 已是中文可读的原样返回
    assert_eq!(friendly("连接库未解锁，请先输入主密码"), "连接库未解锁，请先输入主密码");
    assert_eq!(friendly("主密码不正确"), "主密码不正确");
}

#[test]
fn close_behavior_normalize_and_default() {
    assert_eq!(normalize_close_behavior("quit"), Some("quit"));
    assert_eq!(normalize_close_behavior(" tray\n"), Some("tray"));
    assert_eq!(normalize_close_behavior("destroy"), Some("destroy"));
    assert_eq!(normalize_close_behavior("ask"), Some("ask"));
    assert_eq!(normalize_close_behavior(""), None);
    assert_eq!(normalize_close_behavior("minimize"), None);
    assert_eq!(CLOSE_BEHAVIOR_DEFAULT, "tray");
    // 非法值写入应报错且不落盘（校验在写文件之前）
    assert!(write_close_behavior("bogus").is_err());
}

#[test]
fn timestamp_stamp_known_values() {
    assert_eq!(timestamp_stamp(0), "19700101-000000");
    assert_eq!(timestamp_stamp(1_700_000_000), "20231114-221320");
    assert_eq!(timestamp_stamp(1_735_689_600), "20250101-000000");
}

#[test]
fn driver_for_all_database_kinds() {
    for kind in [
        AssetKind::Mysql,
        AssetKind::Postgres,
        AssetKind::Sqlite,
        AssetKind::Duckdb,
        AssetKind::SqlServer,
        AssetKind::Mongo,
        AssetKind::Redis,
        AssetKind::Clickhouse,
        AssetKind::Elasticsearch,
        AssetKind::Cassandra,
        AssetKind::Doris,
        AssetKind::Starrocks,
        AssetKind::Tdengine,
    ] {
        let driver = driver_for(kind).unwrap();
        assert_eq!(driver.kind(), kind.as_str());
    }
    for kind in [AssetKind::Ssh, AssetKind::Docker, AssetKind::Ftp, AssetKind::Telnet] {
        assert!(driver_for(kind).is_err(), "{kind} 不是数据库连接");
    }
}

#[test]
fn setting_u64_and_log_name_parsing() {
    assert_eq!(parse_setting_u64(Some("\"15\"")), Some(15));
    assert_eq!(parse_setting_u64(Some("30")), Some(30));
    assert_eq!(parse_setting_u64(Some("\"0\"")), Some(0));
    assert_eq!(parse_setting_u64(Some("abc")), None);
    assert_eq!(parse_setting_u64(None), None);
    assert_eq!(sanitize_log_name("../../etc/passwd"), "_.._etc_passwd");
    assert_eq!(sanitize_log_name("ssh-2026.log"), "ssh-2026.log");
    assert_eq!(sanitize_log_name(""), "terminal.log");
}

#[test]
fn isolation_level_sql_mapping() {
    // MySQL / PG 前置 SET，中文与 JSON 字符串两种存法都认
    assert_eq!(
        isolation_level_sql(AssetKind::Mysql, Some("\"读已提交\"")).as_deref(),
        Some("SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED")
    );
    assert_eq!(
        isolation_level_sql(AssetKind::Postgres, Some("串行化")).as_deref(),
        Some("SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL SERIALIZABLE")
    );
    // 缺失/无法识别用默认可重复读
    assert_eq!(
        isolation_level_sql(AssetKind::Mysql, None).as_deref(),
        Some("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
    );
    assert_eq!(
        isolation_level_sql(AssetKind::Postgres, Some("bogus")).as_deref(),
        Some("SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL REPEATABLE READ")
    );
    // 不支持的类型跳过
    assert_eq!(isolation_level_sql(AssetKind::Sqlite, Some("读已提交")), None);
    assert_eq!(isolation_level_sql(AssetKind::Redis, None), None);
}

#[test]
fn version_compare_and_update_info() {
    assert!(version_newer("v0.2.0", "0.1.0"));
    assert!(version_newer("0.1.1", "0.1.0"));
    assert!(!version_newer("v0.1.0", "0.1.0"));
    assert!(!version_newer("v0.0.9", "0.1.0"));
    // 同核心正式版 > 预发布版；预发布之间按后缀比
    assert!(version_newer("v0.2.0", "0.2.0-beta.1"));
    assert!(!version_newer("v0.2.0-beta.1", "0.2.0"));
    assert!(version_newer("v0.2.0-beta.2", "0.2.0-beta.1"));
    assert!(!version_newer("not-a-version", "0.1.0"));

    let release = serde_json::json!({
        "tag_name": "v9.9.9",
        "html_url": "https://github.com/xiaoyi0523/LmDesk/releases/tag/v9.9.9"
    });
    let info = update_info_from_release("稳定通道", &release);
    assert!(info.has_update);
    assert!(info.message.contains("稳定通道") && info.message.contains("v9.9.9"), "{}", info.message);
    assert!(info.url.is_some());
    let old = serde_json::json!({ "tag_name": "v0.0.1" });
    assert!(!update_info_from_release("测试通道", &old).has_update);
}

#[test]
fn ssh_and_ftp_params_validation() {
    let mut asset = Asset::new("主机", AssetKind::Ssh);
    assert!(ssh_params(&asset).is_err(), "缺主机应报错");
    asset.host = Some("10.0.0.1".into());
    asset.username = Some("deploy".into());
    asset.password = Some("pw".into());
    let params = ssh_params(&asset).unwrap();
    assert_eq!(params.host, "10.0.0.1");
    assert_eq!(params.port, 22);

    let mut ftp = Asset::new("FTP", AssetKind::Ftp);
    assert!(ftp_params(&ftp).is_err());
    ftp.host = Some("ftp.example.com".into());
    let params = ftp_params(&ftp).unwrap();
    assert_eq!(params.port, 21);
    assert_eq!(params.username, "anonymous");
}

#[test]
fn docker_params_from_asset() {
    // TCP 直连
    let mut asset = Asset::new("docker", AssetKind::Docker);
    asset.host = Some("192.168.1.10".into());
    asset.port = Some(2375);
    match docker_params(&asset).endpoint {
        lm_docker::DockerEndpoint::Tcp { addr } => assert_eq!(addr, "192.168.1.10:2375"),
        other => panic!("应为 Tcp，实际 {other:?}"),
    }
    // 本机 socket
    asset.host = Some("/var/run/docker.sock".into());
    assert!(matches!(
        docker_params(&asset).endpoint,
        lm_docker::DockerEndpoint::UnixSocket { .. }
    ));
    // SSH 跳板
    asset.host = None;
    asset.extra = serde_json::json!({"ssh": {"host": "jump.example.com", "username": "ops", "password": "pw"}});
    let params = docker_params(&asset);
    assert_eq!(params.ssh.as_ref().unwrap().host, "jump.example.com");
}

#[test]
fn cache_key_and_fingerprints() {
    let mut asset = Asset::new("x", AssetKind::Ssh);
    asset.host = Some("h".into());
    asset.password = Some("secret-pw".into());
    let fp = ssh_fingerprint(&asset);
    assert!(!fp.contains("secret-pw"), "指纹不应含明文密码");
    // 改密码指纹变化（缓存失效）
    asset.password = Some("other-pw".into());
    assert_ne!(ssh_fingerprint(&asset), fp);
    // 有 id 用 id 作键，无 id 用指纹
    asset.id = "asset-1".into();
    assert_eq!(asset_cache_key(&asset, &fp), "asset:asset-1");
    asset.id = String::new();
    assert_eq!(asset_cache_key(&asset, &fp), format!("params:{fp}"));
    // Docker 指纹不含明文凭证且随参数变化
    let mut docker = Asset::new("d", AssetKind::Docker);
    docker.extra = serde_json::json!({"ssh": {"host": "j", "username": "u", "password": "docker-secret"}});
    let dfp = docker_fingerprint(&docker);
    assert!(!dfp.contains("docker-secret"));
    docker.host = Some("10.0.0.2".into());
    assert_ne!(docker_fingerprint(&docker), dfp);
}

#[test]
fn which_cli_and_dir_size() {
    assert!(which_cli("sh").is_some());
    assert!(which_cli("lmdesk-no-such-cli-xyz").is_none());

    let dir = std::env::temp_dir().join(format!(
        "lmdesk-test-dirsize-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), b"12345").unwrap();
    std::fs::write(dir.join("sub").join("b.txt"), b"123").unwrap();
    assert_eq!(dir_size(&dir), 8);
    assert_eq!(dir_size(&dir.join("不存在")), 0);
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn isolation_level_sql_ids_and_sqlserver() {
    // 稳定 id 与 SQLServer（审计四-24）
    assert_eq!(
        isolation_level_sql(AssetKind::SqlServer, Some("read-committed")).as_deref(),
        Some("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
    );
    assert_eq!(
        isolation_level_sql(AssetKind::Mysql, Some("serializable")).as_deref(),
        Some("SET SESSION TRANSACTION ISOLATION LEVEL SERIALIZABLE")
    );
    assert_eq!(
        isolation_level_sql(AssetKind::Doris, Some("read-uncommitted")).as_deref(),
        Some("SET SESSION TRANSACTION ISOLATION LEVEL READ UNCOMMITTED")
    );
}

#[test]
fn update_manifest_url_channels() {
    assert_eq!(
        update_manifest_url("stable", "").unwrap(),
        "https://github.com/xiaoyi0523/LmDesk/releases/latest/download/latest.json"
    );
    assert_eq!(
        update_manifest_url("beta", "v0.2.0-beta.1").unwrap(),
        "https://github.com/xiaoyi0523/LmDesk/releases/download/v0.2.0-beta.1/latest-beta.json"
    );
    assert!(update_manifest_url("beta", "").is_err());
}

#[test]
fn windows_services_language_independent_parse() {
    // 中文 Windows 上 Get-Service JSON 结构不变（审计四-29）
    let json = r#"[{"Name":"MySQL80","Status":4},{"Name":"Redis","Status":1}]"#;
    assert_eq!(
        crate::scan::parse_windows_services_json(json),
        vec![("MySQL80".to_string(), true), ("Redis".to_string(), false)]
    );
    let reg = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\MySQL80\n\
               HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Redis\n";
    assert_eq!(
        crate::scan::parse_windows_services_registry(reg),
        vec![("MySQL80".to_string(), false), ("Redis".to_string(), false)]
    );
}
