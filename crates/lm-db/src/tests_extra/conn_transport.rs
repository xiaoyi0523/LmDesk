use super::*;

// ---------------------------------------------------------------- 连接配置

#[test]
pub(super) fn conn_config_ssl_matrix() {
    // ssl_mode 归一键各种取值
    for (mode, want_verify) in [
        ("verify_ca", true),
        ("verify_identity", true),
        ("verify-full", true),
        ("required", false),
        ("require", false),
        ("no_verify", false),
        ("disabled", false),
    ] {
        let p = params(json!({"ssl_mode": mode, "config": {"sslEnabled": true}}));
        let ssl = p.ssl_config(false);
        assert_eq!(ssl.requires_hostname_verify(), matches!(mode, "verify_identity" | "verify-full"), "{mode}"); let _ = want_verify;
        let _ = ssl.check_cert_files("MySQL");
    }
    // scheme 触发启用
    let p = params(json!({"scheme": "https"}));
    assert!(p.ssl_config(false).enabled);
    let p = params(json!({"tls": true}));
    assert!(p.ssl_config(false).enabled);
    // ssl_verify=false
    let p = params(json!({"ssl_verify": false, "config": {"sslEnabled": true}}));
    assert_eq!(p.ssl_config(false).verify, SslVerify::RequiredNoVerify);
    // sslMode 文案矩阵
    for mode in ["VerifyCA", "VerifyFull", "校验", "不校验", "Require", "Preferred", ""] {
        for tls_tab in [true, false] {
            let p = params(json!({"config": {"sslEnabled": true, "sslMode": mode}}));
            let _ = p.ssl_config(tls_tab);
        }
    }
    // 禁用时 verify=Preferred
    let p = params(json!({"config": {"sslEnabled": false, "sslMode": "VerifyFull"}}));
    let ssl = p.ssl_config(false);
    assert!(!ssl.enabled);
    assert_eq!(ssl.verify, SslVerify::Preferred);
    assert!(!ssl.requires_hostname_verify());
    // 证书路径来源 extra 与 config
    let p = params(json!({
        "ssl_ca": "/tmp/ca.pem",
        "config": {"sslEnabled": true, "sslCert": "/tmp/c.pem", "sslKey": "/tmp/k.pem", "sslKeyPassword": "pw"}
    }));
    let ssl = p.ssl_config(false);
    assert_eq!(ssl.ca.as_deref(), Some("/tmp/ca.pem"));
    assert!(ssl.check_cert_files("MySQL").is_err()); // 文件不存在
    // 临时真实文件通过校验
    let dir = std::env::temp_dir().join(format!("lmdb-ssl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["ca.pem", "c.pem", "k.pem"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let p = params(json!({"config": {
        "sslEnabled": true,
        "sslCa": dir.join("ca.pem").to_string_lossy(),
        "sslCert": dir.join("c.pem").to_string_lossy(),
        "sslKey": dir.join("k.pem").to_string_lossy(),
        "sslKeyPassword": "pw"
    }}));
    assert!(p.ssl_config(false).check_cert_files("MySQL").is_ok());
    // 只有 key password 无 cert/key 报错
    let p = params(json!({"config": {"sslEnabled": true, "sslKeyPassword": "pw"}}));
    assert!(p.ssl_config(false).check_cert_files("MySQL").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
pub(super) fn conn_config_proxy_programmatic_and_editor() {
    // extra.proxy 对象式
    for (mode, ok) in [("http", true), ("HTTP", true), ("socks5", true), ("SOCKS5", true), ("ftp", false)] {
        let p = params(json!({"proxy": {"mode": mode, "host": "127.0.0.1", "port": 8080}}));
        assert_eq!(p.proxy_config().is_ok(), ok, "{mode}");
    }
    // 缺 mode 返回 None
    let p = params(json!({"proxy": {"host": "h", "port": 1}}));
    assert_eq!(p.proxy_config().unwrap(), None);
    // 缺 host / 坏端口
    assert!(params(json!({"proxy": {"mode": "http", "port": 8080}})).proxy_config().is_err());
    assert!(params(json!({"proxy": {"mode": "http", "host": "h", "port": 0}})).proxy_config().is_err());
    assert!(params(json!({"proxy": {"mode": "http", "host": "h", "port": 70000}})).proxy_config().is_err());
    // 超时夹取与账号
    let p = params(json!({"proxy": {"mode": "socks5", "host": "h", "port": 1080, "username": "u", "password": "pw", "timeout_secs": 9999}}));
    let proxy = p.proxy_config().unwrap().unwrap();
    assert_eq!(proxy.mode, ProxyMode::Socks5);
    assert!(proxy.timeout <= Duration::from_secs(600));
    // editor config：off/none/坏 mode/缺端口
    for mode in ["off", "none", "关闭", ""] {
        let p = params(json!({"config": {"proxyMode": mode}}));
        assert_eq!(p.proxy_config().unwrap(), None, "{mode}");
    }
    assert!(params(json!({"config": {"proxyMode": "FTP", "proxyHost": "h", "proxyPort": 1}})).proxy_config().is_err());
    assert!(params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "h"}})).proxy_config().is_err());
    // transport_needed/resolved
    let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "h", "proxyPort": 8080}}));
    assert!(p.transport_needed().unwrap());
    assert!(!p.transport_resolved());
    let p = params(json!({"transport_resolved": true}));
    assert!(p.transport_resolved());
    assert!(!p.transport_needed().unwrap());
    // ssh 隧道 extra 式
    let p = params(json!({"ssh_tunnel_enabled": "true", "ssh_tunnel_id": "ssh-9"}));
    assert_eq!(p.ssh_tunnel_id().unwrap().as_deref(), Some("ssh-9"));
    let p = params(json!({"config": {"sshTunnelEnabled": "yes"}}));
    let _ = p.ssh_tunnel_id();
}

#[test]
pub(super) fn conn_config_timeout_encoding_expiry_params() {
    // timeout 优先级与夹取
    let p = params(json!({"connect_timeout_ms": 1500}));
    assert_eq!(p.connect_timeout(5), Duration::from_millis(1500));
    let p = params(json!({"timeout_ms": "2000"}));
    assert_eq!(p.connect_timeout(5), Duration::from_millis(2000));
    let p = params(json!({"timeout_ms": 1}));
    assert!(p.connect_timeout(5) >= Duration::from_millis(100));
    let p = params(json!({"timeout_ms": 999_999_999u64}));
    assert!(p.connect_timeout(5) <= Duration::from_secs(600));
    let p = params(json!({"config": {"timeout": -3}}));
    assert_eq!(p.connect_timeout(5), Duration::from_secs(5));
    let p = params(json!({}));
    assert_eq!(p.connect_timeout(0), Duration::from_secs(1));
    // config() 与 encoding
    let p = params(json!({"config": {"encoding": "gbk"}}));
    assert_eq!(p.config_encoding().as_deref(), Some("gbk"));
    let p = params(json!({"config": {"encoding": "自动"}}));
    assert_eq!(p.config_encoding(), None);
    let p = params(json!({"config": {"encoding": "  "}}));
    assert_eq!(p.config_encoding(), None);
    let p = params(json!({}));
    assert_eq!(p.config_encoding(), None);
    assert!(p.config().is_null() || p.config().is_object());
    // 过期
    assert!(params(json!({})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": ""}})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": "2999-01-01"}})).ensure_not_expired("x").is_ok());
    assert!(params(json!({"config": {"expireAt": "2000-01-01"}})).ensure_not_expired("x").is_err());
    assert!(params(json!({"config": {"expireAt": "2000-01-01 00:00:00"}})).ensure_not_expired("x").is_err());
    assert!(params(json!({"config": {"expireAt": "2000-01-01T00:00:00"}})).ensure_not_expired("x").is_err());
    let _ = params(json!({"config": {"expireAt": "not-a-date"}})).ensure_not_expired("x");
    let _ = params(json!({"config": {"expireAt": "2999-13-40"}})).ensure_not_expired("x");
    // params_table extra 式
    let p = params(json!({"params": {"a": "1", "b": null, "c": 3}}));
    let table = p.params_table();
    assert!(table.iter().any(|(k, _)| k == "a"));
    // validated 空 allowed
    let p = params(json!({"config": {"params": [{"name": "x", "value": "1"}]}}));
    assert!(p.validated_params("L", &[]).is_err());
    assert!(p.validated_params("L", &["X"]).is_ok()); // 大小写不敏感
}

// ---------------------------------------------------------------- transport

#[tokio::test]
pub(super) async fn transport_proxy_error_branches() {
    use crate::conn_config::{ProxyConfig, ProxyMode};
    use crate::transport::{probe_proxy, start_proxy_forward};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let proxy = |mode: ProxyMode, port: u16| ProxyConfig {
        mode,
        host: "127.0.0.1".into(),
        port,
        username: None,
        password: None,
        timeout: Duration::from_millis(300),
    };
    // 目标无效
    assert!(start_proxy_forward(&proxy(ProxyMode::Socks5, 1), " ", 3306).await.is_err());
    assert!(start_proxy_forward(&proxy(ProxyMode::Socks5, 1), "h", 0).await.is_err());
    // 代理端口无人监听
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);
    assert!(probe_proxy(&proxy(ProxyMode::Socks5, dead_port), "127.0.0.1", 3306).await.is_err());
    assert!(probe_proxy(&proxy(ProxyMode::Http, dead_port), "example.com", 80).await.is_err());

    // 脚本化假代理：逐连接按脚本回复
    async fn scripted(replies: Vec<Vec<u8>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for reply in replies {
                if let Ok((mut stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf).await;
                        if !reply.is_empty() {
                            let _ = stream.write_all(&reply).await;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    });
                }
            }
        });
        port
    }

    // SOCKS5 版本异常 / 拒绝认证方式 / 不支持方式
    for reply in [vec![4u8, 0], vec![5, 0xff], vec![5, 3]] {
        let port = scripted(vec![reply]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "127.0.0.1", 3306).await.is_err());
    }
    // SOCKS5 认证失败（选 2 后回复失败）——脚本只回一包不够，单独起
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 64];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 2]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[1, 1]).await;
            }
        });
        let mut p = proxy(ProxyMode::Socks5, port);
        p.username = Some("u".into());
        p.password = Some("p".into());
        assert!(probe_proxy(&p, "127.0.0.1", 3306).await.is_err());
    }
    // SOCKS5 CONNECT 回复各错误码 + 地址类型异常 + 域名/IPv6 目标
    for code in [1u8, 2, 3, 4, 5, 6, 7, 8, 99] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 256];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 0]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, code, 0, 1, 127, 0, 0, 1, 0, 0]).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "db.example.com", 3306).await.is_err(), "code {code}");
    }
    // SOCKS5 成功：域名型绑定地址 / IPv6 目标
    for (target, bound) in [
        ("db.example.com", vec![5u8, 0, 0, 3, 4, b'h', b'o', b's', b't', 0, 80]),
        ("::1", vec![5u8, 0, 0, 4, 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1, 0, 80]),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 256];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&[5, 0]).await;
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(&bound).await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), target, 3306).await.is_ok(), "{target}");
    }
    // SOCKS5 超长账号/主机名
    {
        let mut p = proxy(ProxyMode::Socks5, dead_port);
        p.username = Some("u".repeat(300));
        let port = scripted(vec![vec![5, 2]]).await;
        p.port = port;
        assert!(probe_proxy(&p, "127.0.0.1", 3306).await.is_err());
        let port = scripted(vec![vec![5, 0]]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), &"a".repeat(300), 3306).await.is_err());
    }
    // HTTP 非 200 / 畸形状态行 / 断开 / IPv6 authority
    for reply in [
        b"HTTP/1.1 502 Bad Gateway\r\n\r\n".to_vec(),
        b"garbage\r\n\r\n".to_vec(),
        Vec::new(),
    ] {
        let port = scripted(vec![reply]).await;
        assert!(probe_proxy(&proxy(ProxyMode::Http, port), "::1", 3306).await.is_err());
    }
    // HTTP 超长响应头
    {
        let mut reply = b"HTTP/1.1 200 OK\r\nX-Pad: ".to_vec();
        reply.extend(std::iter::repeat(b'a').take(20 * 1024));
        let port = scripted(vec![reply]).await;
        let mut p = proxy(ProxyMode::Http, port);
        p.timeout = Duration::from_secs(5);
        assert!(probe_proxy(&p, "example.com", 80).await.is_err());
    }
    // 超时：代理不回复
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((_stream, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
        assert!(probe_proxy(&proxy(ProxyMode::Socks5, port), "127.0.0.1", 3306).await.is_err());
    }
    // 转发句柄 drop/stop 与代理失败关连接
    {
        let handle = start_proxy_forward(&proxy(ProxyMode::Socks5, dead_port), "127.0.0.1", 3306).await.unwrap();
        let addr = handle.local_addr();
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut buf = [0u8; 4];
        let _ = tokio::time::timeout(Duration::from_secs(2), client.read(&mut buf)).await;
        handle.stop();
    }
}


#[test]
pub(super) fn table_stats_text_cells_parse_and_empty() {
    assert_eq!(TableStats::parse_u64_text(Some("123")), Some(123));
    assert_eq!(TableStats::parse_u64_text(Some("123.0")), Some(123));
    assert_eq!(TableStats::parse_u64_text(Some(" 0 ")), Some(0));
    assert_eq!(TableStats::parse_u64_text(Some("")), None);
    assert_eq!(TableStats::parse_u64_text(None), None);
    assert_eq!(TableStats::parse_u64_text(Some("-1")), None);
    // 全空（视图无统计）不组装 stats；空串文本列视为缺失
    assert_eq!(
        TableStats::from_text_cells(None, None, None, None, None, None, None, None),
        None
    );
    let only_engine = TableStats::from_text_cells(
        None, None, None, None,
        Some(" InnoDB ".into()), Some("".into()), None, None,
    )
    .unwrap();
    assert_eq!(only_engine.engine.as_deref(), Some("InnoDB"));
    assert_eq!(only_engine.collation, None);
    // serde：无 stats 时不输出该字段，旧 JSON 可反序列化
    let json = serde_json::to_value(TreeNode::new("t", "table")).unwrap();
    assert!(json.get("stats").is_none());
    let old: TreeNode = serde_json::from_value(json!({"name":"t","kind":"table"})).unwrap();
    assert_eq!(old.stats, None);
}
