//! 覆盖率补强测试（纯函数分支 + mock daemon / 代理 / 假 docker CLI 全路径）。

use super::*;
use serde_json::json;

const TEST_CERT_PEM: &str = "-----BEGIN CERTIFICATE-----\nMIIDCTCCAfGgAwIBAgIUDvuYdwpiorEcoxfRb5kiUiwnA6swDQYJKoZIhvcNAQEL\nBQAwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTI2MTIyMjIzMTIwNFoXDTM2MTIx\nOTIzMTIwNFowFDESMBAGA1UEAwwJbG9jYWxob3N0MIIBIjANBgkqhkiG9w0BAQEF\nAAOCAQ8AMIIBCgKCAQEAmqq78EiEpVwh3ni/uTOdYY4/onfkHTCJC+2cv7kefLL8\nLqEAzTtxm8ZZJbeoMvTiuXxXmybaf22pLiszx5sA7quhnuTy+6gKB6jEi4KQxxbD\n/hSquDqYaJCcV4CR1HjJ+kGv0S9PkGlm+oJLwKjN15dPdTIVL7FJz7ePTplCOqVQ\nvrRSTlDGCyD+TaUl4+H2kT1pjF8HNotlXUrlY+RoivKRKEbbkLP0aBQIcGNpV5Zn\ngbyLOKc5dfMH52pboyDYJN8RlMDF/mjEwD5hbXwpTJRbi+TijCg8RRjXIDtrureM\n0jAWlB5Vt06zuycX9nFZWhkorHVjGHdLrVVTXTWykQIDAQABo1MwUTAdBgNVHQ4E\nFgQUl590JzWHZUcSCiBTtGk+iytM3XowHwYDVR0jBBgwFoAUl590JzWHZUcSCiBT\ntGk+iytM3XowDwYDVR0TAQH/BAUwAwEB/zANBgkqhkiG9w0BAQsFAAOCAQEADXat\nWUvfJw7aV8Em8jbA6CZAVplIkccwCPnYmIBkFxe9kBtBRn+wU328hxh/RyP0KWp1\nKAtOtl9YIQ+Ed3CYRvESbAWsCz/trnwRYKv8+RV2qEr28YZuTTMb0zhQaSZnc1iT\nRfLPcd8tmeM38E7ZVtUM2SXSOnOQTdgI3ggdICkAFkz/F3N1BaZ2+pP+7LTmQqFH\nM93AZU8Q4HXnniOCJwjjgO+ronegCl5COqAuRPJfw1P0Vj5c9+yAZbNdq4WHApvH\n6bBNyfm+pVp9WsjZpaVv24lMnF9XSsCzR2EkhlIRCwn7enzg2uDlU0e4nwERbtkV\nR798LXLpxzsnUnYO6g==\n-----END CERTIFICATE-----\n";
const TEST_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCaqrvwSISlXCHe\neL+5M51hjj+id+QdMIkL7Zy/uR58svwuoQDNO3Gbxlklt6gy9OK5fFebJtp/baku\nKzPHmwDuq6Ge5PL7qAoHqMSLgpDHFsP+FKq4OphokJxXgJHUeMn6Qa/RL0+QaWb6\ngkvAqM3Xl091MhUvsUnPt49OmUI6pVC+tFJOUMYLIP5NpSXj4faRPWmMXwc2i2Vd\nSuVj5GiK8pEoRtuQs/RoFAhwY2lXlmeBvIs4pzl18wfnalujINgk3xGUwMX+aMTA\nPmFtfClMlFuL5OKMKDxFGNcgO2u6t4zSMBaUHlW3TrO7Jxf2cVlaGSisdWMYd0ut\nVVNdNbKRAgMBAAECggEAF8Qtje4ux9Qg9jUazOQkBmYb3CTNHjkjjfwsrn9NMn80\nZhviaib8vaGceEHA7FeZ8UOsmJA/Wf5pVUlZMw5b9dDUzHxE5Cu9otCppwBgq98R\nLd1SIG4MlmDGTWHZxsrqynRGhn/dG4U+yDa2Wjv2KW88S/durv3wqCT+Necx+J3K\nSTgdJ9MY/33KaYjEL5QNAOX2qtRrdn8q6Qn5VHP/+3bMrE7Q37NhBaHh32Y87Sup\ngoSWNT8TqB8dJCMJAUNcm3OcaGhg4WfmylQVcLjykNJh2wcZCsEsqYDW3/ro7GFJ\nsI4shxSiOdH0QyqusyCd/iUe0d97RKgMbLW/rdfLqwKBgQDS7F6lRX8U+VJuBEX3\nYYHWi0vb+i+PhX2P3z2udlIfOoks1cqt8eEmSesOv87isSYKOU/8AZ57hwBR8+jZ\nW7lj1GXbwU6i/FxT3F1r+0CAe2ecckwclVnnaVCluizSrQh8peJSE6G64GSRXMkz\njfdbIxQ0Ds3a0eI143WXOxQQzwKBgQC7uJLApe0CxQqfZ1ngN5tg/ME596M2sVsT\nzmJdZDot+ZexPiYSydD4HNcyUfLQ61b25Whb+I4qVdTy9GdirF279HHXgG1P61c2\nEsVEyhcSVPhcyZLFsC55mYkQRGsHwOugXR16i98DfD8taS9JXyBX9NIdZ1XTiwuR\nvxdVPYkenwKBgQCQcO4foAf3BQY98Q846b1QfvPkIOCRGIl0DRzgbIawfBWUbpPt\nqsbUwaoG37N96nJybe0oVrOBRGIjvTSoJPhANSPL6gU/+DIB+9a+K8FwOxIpQNx+\ndoiqwKRJ2cT4QSaetbrXGjqXDzPPmArxEzdhYhRj0f+G6lRPMwVEG2ESYQKBgF5j\nk17Mz5zZ6Np4BCgKrdUZoir8ipPAn/QYjTs6X0qouo6Dmm9ODQYEsmv56qcD/olM\nlqnQE+PTnqy/GZDy7HrKkcdzKwPJaOOmkoxhNTKhiPRW4rcGPIgmHFYSoOKYLaJH\nz7/DvtIo0jeKMR2qeD/huRjR0cT5oEqblCbnNyAvAoGAZHINU6BA7aGXlElIVxfo\nNPW+r50pVOAbscYkM2mwao40enWWLorhDB7duBmq5UZpZoywKWBpyLc38BpiNL5k\n/FmTOCXylOqlkkLRbjgb/7bc6n9r3UYh67KF6LRiS5VFIrfQtmqY7O0Yk82lUU4g\nijUpbP8O8qhL18aRSiqZp/s=\n-----END PRIVATE KEY-----\n";
const TEST_KEY2_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQDzpgekxNzEhDKQ\nT1JlZbdsFicKM8u22mfiCqFIXp9jKAdAnSVtt/MJTTPeF0Ylh91ggHZEI9GIm18V\n7X7nQs9PfKCs27uMS4p8FdIiavrrgdKKE7PFJUVZ1LZGF8bnVPnn770RzPupHksk\n/93iu33X+MZEe+YZzcUOrt6KkSiimRdBOGwY/n2ZgxKV+cC/VWtURb3GgvZ1UBsf\nOj5cQA5WtS5Mddbk77UZLKy308smKWhKioH8k44N6S3ZiIxXi28j0acQR4yYiUrC\nHnuKo1ZB4BrSuAF0AsJ0u9AZjBa+ibyCxt4u+fkq2tmtjivphJN9M31HoYm4fuVZ\n1w11a78HAgMBAAECggEAB9GBF0l16Bxx3u2csEJGU4KWeB5XYCO8B6XdrQvUQ4NK\nUEl6pP2tH9RJYMwQZS3p7anRobgghiiuMW7wjo03R86w/TsD1qmp5PdyScZzDNGa\npvGg6CedBRftTWx/5nZ0mnu37nVMcg3VzXckcJ0hmaeS/SmYpaVTuHfmDj5ANo9x\nB0U7W++k8VPSZw9EMbaqxZaHBs/tY5RO3zIn7yUqzmCdrmDnkz3ieHRjhRxhsh/q\n8wt90HNMZLo1W0Hnq784Rx+0jFrdWayLnz+6VYdh+6jXthznpzfBFwG47cw9BO41\nmqohV/0xMkvhc46i1eKtD/0yW2aucqzgFDfsCAYPUQKBgQD64NeP63VZBZirs6FZ\nVIJWxmcOmLjD4vHTdan1jU6d6IYxXo00Ptgs2JGuvM95cKF2w57EU7+SLo+wMg2F\n72CT6JhYRI9kJAAtuwK499QsE1d3aT7sy4qKVo0GQvHj3Sqwto+lyiLdscLrYAA6\n9KAI5SwgiqoNwUZQ9ow+JDijrwKBgQD4n2c8M/yuIxmLave4AWwom9UdTc+HemyW\n2QkGjNS3dHZQrks+M/lgxS/+aBmGHQye/4CihUTY7rxypEijHezFRyfRhwNNRis5\nDQfY0agmCaum02zvoxBYZ9pQpxtgoW9K/crg+gReXZKqkTnmLkmVlyUk6aMkpClF\nfq56HLj4KQKBgCNWLiawZJwAZMuyhoR9mco9MeDldAjrW2KMjT7wA2XMjbJAfiUg\nwPQ4IPT61UJmsed3kFJY9X/SnRyVQEBgQjszJNox9fyF8Zx/XdfN2I3Iv6YrJdjW\nppHrtPtvzIBq84tme38/pH+TfUAICqBDOpNmLDv9LAy573yR7ZkHIw8zAoGAbgyY\n9KQKV8Y/m1+40OEIUB1SQwtbLhu5jzf4b8bMrXvGl0XfFmSJIRWHffP0QFIBcSul\nc8rLw75A+fnQESvAzz4E2RELHBxQK4uiCo4bAONM8KYrVRN3u7oUf5jIXIh4q9gV\nAmqInoCK2Cc6WrHobmed0G3+gcyMXC+L6Y9nLKkCgYB2ISy+x/v2BUDeSB4byZgL\n2ixAIXSuBAm1OwmClPjWBE756BdtSbq6g5Iyobx6+o6eMUAVs9JKHNxRJnk7TE/N\n67k4hlcdmfHIQaaGy+yhJ9R50u7qIzk47AoqdiKzbLU2cZVHC3luLmdT814ce5Tl\nSzVnT70hs1Z2Q6vFVuSN5Q==\n-----END PRIVATE KEY-----\n";

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lmdesk-docker-cov-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn cov_pure_params() {
    // DockerError Display 全变体
    assert!(DockerError::InvalidParams("x".into()).to_string().contains('x'));
    assert!(DockerError::Connect("x".into()).to_string().contains('x'));
    assert!(DockerError::Api("x".into()).to_string().contains('x'));
    assert!(DockerError::Unsupported("x".into()).to_string().contains('x'));
    assert!(DockerError::Compose { code: Some(1), stderr: "boom".into() }
        .to_string()
        .contains("boom"));
    assert!(DockerError::Compose { code: None, stderr: "boom".into() }
        .to_string()
        .contains("None"));
    let io: DockerError = std::io::Error::new(std::io::ErrorKind::Other, "io boom").into();
    assert!(io.to_string().contains("io boom"));
    // api/to_json
    assert_eq!(api(Ok::<_, bollard::errors::Error>(3)).unwrap(), 3);
    assert!(to_json(json!({"a": 1})).is_ok());
    // endpoint 默认/serde
    #[cfg(unix)]
    assert!(matches!(DockerEndpoint::default(), DockerEndpoint::UnixSocket { .. }));
    #[cfg(not(unix))]
    assert!(matches!(DockerEndpoint::default(), DockerEndpoint::NamedPipe { .. }));
    let ep: DockerEndpoint = serde_json::from_value(json!({"kind": "tcp", "addr": "h:2375"})).unwrap();
    assert_eq!(ep, DockerEndpoint::Tcp { addr: "h:2375".into() });
    let params = DockerParams::default();
    assert_eq!(params.timeout_secs, 30);
    let params2: DockerParams = serde_json::from_value(json!({})).unwrap();
    assert_eq!(params2.timeout_secs, 30);
    // validate 分支
    let mut p = DockerParams::default();
    p.endpoint = DockerEndpoint::UnixSocket { path: " ".into() };
    assert!(p.validate().is_err());
    p.endpoint = DockerEndpoint::Tcp { addr: "has space".into() };
    assert!(p.validate().is_err());
    p.endpoint = DockerEndpoint::Ssh { addr: "".into() };
    assert!(p.validate().is_err());
    p.endpoint = DockerEndpoint::NamedPipe { path: "".into() };
    assert!(p.validate().is_err());
    p.endpoint = DockerEndpoint::UnixSocket { path: "/tmp/x.sock".into() };
    p.tls = Some(DockerTlsParams::default());
    assert!(p.validate().is_err());
    p.tls = None;
    p.timeout_secs = 0;
    assert!(p.validate().is_err());
    p.timeout_secs = 5;
    p.proxy = Some(DockerProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: 1080,
        ..Default::default()
    });
    assert!(p.validate().is_err());
    p.endpoint = DockerEndpoint::Tcp { addr: "127.0.0.1:2375".into() };
    assert!(p.validate().is_ok());
    p.registry_proxy = Some(DockerProxy { kind: "weird".into(), ..Default::default() });
    assert!(p.validate().is_err());
    // effective_ssh
    assert!(DockerParams::default().effective_ssh().unwrap().is_none());
    let mut p = DockerParams::default();
    p.endpoint = DockerEndpoint::Ssh { addr: "ssh://root@h:2222".into() };
    let ssh = p.effective_ssh().unwrap().unwrap();
    assert_eq!(ssh.host, "h");
    assert_eq!(ssh.port, 2222);
    p.endpoint = DockerEndpoint::Ssh { addr: "bad".into() };
    assert!(p.effective_ssh().is_err());
}

#[test]
fn cov_pure_ssh_tls_proxy() {
    // DockerSshParams validate 全分支
    let base = DockerSshParams {
        host: "h".into(),
        username: "root".into(),
        password: Some("pw".into()),
        ..Default::default()
    };
    assert!(base.validate().is_ok());
    for mutate in [
        |s: &mut DockerSshParams| s.host = " ".into(),
        |s: &mut DockerSshParams| s.host = "a b".into(),
        |s: &mut DockerSshParams| s.port = 0,
        |s: &mut DockerSshParams| s.username = "".into(),
        |s: &mut DockerSshParams| s.password = None,
        |s: &mut DockerSshParams| s.socket_path = "relative".into(),
        |s: &mut DockerSshParams| {
            s.remote_host = Some("127.0.0.1".into());
        },
        |s: &mut DockerSshParams| {
            s.remote_host = Some(" ".into());
            s.remote_port = Some(2375);
        },
        |s: &mut DockerSshParams| {
            s.remote_host = Some("127.0.0.1".into());
            s.remote_port = Some(0);
        },
    ] {
        let mut s = base.clone();
        mutate(&mut s);
        assert!(s.validate().is_err());
    }
    let mut s = base.clone();
    s.password = None;
    s.private_key_path = Some("/tmp/key".into());
    assert!(s.validate().is_ok());
    s.remote_host = Some("127.0.0.1".into());
    s.remote_port = Some(2375);
    assert!(s.validate().is_ok());
    // from_extra 对象/扁平/无 host
    let ssh = DockerSshParams::from_extra(&json!({"ssh": {
        "host": "h1", "port": "2222", "user": "u1", "key_path": "/k",
        "socket_path": "/run/docker.sock", "remote_host": "127.0.0.1", "remote_port": 2375
    }}))
    .unwrap();
    assert_eq!(ssh.port, 2222);
    assert_eq!(ssh.username, "u1");
    assert_eq!(ssh.private_key_path.as_deref(), Some("/k"));
    let ssh = DockerSshParams::from_extra(&json!({
        "ssh_host": "h2", "ssh_port": 2200, "ssh_username": "u2", "ssh_password": "pw"
    }))
    .unwrap();
    assert_eq!(ssh.host, "h2");
    assert!(DockerSshParams::from_extra(&json!({})).is_none());
    assert!(DockerSshParams::from_extra(&json!({"ssh": {"host": " "}})).is_none());
    // to_ssh_params
    let p = base.to_ssh_params(0);
    assert_eq!(p.host, "h");
    // parse_ssh_addr
    assert!(parse_ssh_addr("root@h").is_err());
    assert!(parse_ssh_addr("ssh://root@h:xx").is_err());
    assert!(parse_ssh_addr("ssh://root@:2222").is_err());
    assert!(parse_ssh_addr("ssh://root@h:0").is_err());
    let s = parse_ssh_addr("ssh://h").unwrap();
    assert_eq!(s.port, 22);
    assert_eq!(s.socket_path, "/var/run/docker.sock");
    let s = parse_ssh_addr("ssh://root@h:2222/run/docker.sock").unwrap();
    assert_eq!(s.socket_path, "/run/docker.sock");
    let s = parse_ssh_addr("ssh://root@h/").unwrap();
    assert_eq!(s.socket_path, "/var/run/docker.sock");
    // DockerTlsParams validate
    let dir = tmp_dir("tls");
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let garbage = dir.join("garbage.pem");
    std::fs::write(&ca, TEST_CERT_PEM).unwrap();
    std::fs::write(&cert, TEST_CERT_PEM).unwrap();
    std::fs::write(&key, TEST_KEY_PEM).unwrap();
    std::fs::write(&garbage, "not pem").unwrap();
    let tls = DockerTlsParams {
        ca_cert: Some(ca.to_string_lossy().into_owned()),
        client_cert: Some(cert.to_string_lossy().into_owned()),
        client_key: Some(key.to_string_lossy().into_owned()),
        verify: true,
    };
    assert!(tls.validate().is_ok());
    let mut t = tls.clone();
    t.ca_cert = None;
    assert!(t.validate().is_err());
    t.verify = false;
    assert!(t.validate().is_ok());
    t.ca_cert = Some(garbage.to_string_lossy().into_owned());
    assert!(t.validate().is_err());
    t.ca_cert = Some("/tmp/lmdesk-no-ca.pem".into());
    assert!(t.validate().is_err());
    let mut t = tls.clone();
    t.client_cert = None;
    assert!(t.validate().is_err());
    t.client_cert = Some(garbage.to_string_lossy().into_owned());
    assert!(t.validate().is_err());
    let mut t = tls.clone();
    t.client_key = Some(garbage.to_string_lossy().into_owned());
    assert!(t.validate().is_err());
    // from_extra 来源
    assert!(DockerTlsParams::from_extra(&json!({}), false).is_none());
    let t = DockerTlsParams::from_extra(&json!({}), true).unwrap();
    assert!(t.verify);
    let t = DockerTlsParams::from_extra(
        &json!({"tls": {"ca": "/ca", "cert": "/cert", "key": "/key", "verify": false}}),
        false,
    )
    .unwrap();
    assert_eq!(t.ca_cert.as_deref(), Some("/ca"));
    assert!(!t.verify);
    let t = DockerTlsParams::from_extra(
        &json!({"config": {"sslEnabled": true, "sslCa": "/ca2", "sslMode": "不校验"}}),
        false,
    )
    .unwrap();
    assert_eq!(t.ca_cert.as_deref(), Some("/ca2"));
    assert!(!t.verify);
    let t = DockerTlsParams::from_extra(
        &json!({"docker_tls": true, "docker_tls_ca": "/ca3", "docker_tls_verify": true}),
        false,
    )
    .unwrap();
    assert_eq!(t.ca_cert.as_deref(), Some("/ca3"));
    // cert_path 目录三件套
    let t = DockerTlsParams::from_extra(
        &json!({"tls": {"cert_path": dir.to_string_lossy()}}),
        false,
    )
    .unwrap();
    assert!(t.ca_cert.unwrap().ends_with("ca.pem"));
    // DockerProxy
    let proxy = DockerProxy::default();
    assert!(!proxy.enabled());
    assert!(proxy.validate().is_ok());
    assert!(proxy.env_vars().is_empty());
    let proxy = DockerProxy {
        kind: "weird".into(),
        host: "h".into(),
        port: 1,
        ..Default::default()
    };
    assert!(proxy.validate().is_err());
    let proxy = DockerProxy {
        kind: "http".into(),
        host: "a b".into(),
        port: 8080,
        ..Default::default()
    };
    assert!(proxy.validate().is_err());
    let proxy = DockerProxy {
        kind: "SOCKS5".into(),
        host: "127.0.0.1".into(),
        port: 1080,
        username: Some("u".into()),
        password: Some("p".into()),
        no_proxy: "*.example.com,localhost,,.local".into(),
    };
    assert!(proxy.enabled());
    assert!(proxy.validate().is_ok());
    assert!(proxy.bypasses("api.example.com"));
    assert!(proxy.bypasses("example.com"));
    assert!(proxy.bypasses("LOCALHOST"));
    assert!(proxy.bypasses("db.local"));
    assert!(!proxy.bypasses("other.com"));
    let env = proxy.env_vars();
    assert!(env.iter().any(|(k, v)| k == "HTTP_PROXY" && v.contains("u:p@")));
    let proxy2 = DockerProxy {
        username: Some("u".into()),
        password: None,
        ..proxy.clone()
    };
    assert!(proxy2.env_vars()[0].1.contains("u@"));
    let proxy3 = DockerProxy {
        username: None,
        password: Some("p".into()),
        ..proxy.clone()
    };
    assert!(!proxy3.env_vars()[0].1.contains('@'));
    // from_extra
    assert!(DockerProxy::from_extra(&json!({})).is_none());
    assert!(DockerProxy::from_extra(&json!({"config": {"proxyMode": "none"}})).is_none());
    let p = DockerProxy::from_extra(&json!({"config": {
        "proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": 1080,
        "proxyUser": "u", "proxyPassword": "p", "proxyNoProxy": "localhost"
    }}))
    .unwrap();
    assert_eq!(p.kind, "socks5");
    assert_eq!(p.port, 1080);
    let p = DockerProxy::from_extra(&json!({
        "proxy_mode": "https", "proxy_host": "127.0.0.1", "proxy_port": "8080"
    }))
    .unwrap();
    assert_eq!(p.kind, "http");
}

#[test]
fn cov_pure_from_asset_parts() {
    // SSH + socket 路径 host
    let p = DockerParams::from_asset_parts(
        Some("/run/docker.sock"),
        None,
        &json!({"ssh": {"host": "h", "username": "root", "password": "pw"}}),
    );
    assert_eq!(p.ssh.unwrap().socket_path, "/run/docker.sock");
    // SSH + 普通 host → remote tcp
    let p = DockerParams::from_asset_parts(
        Some("10.0.0.5"),
        Some(2375),
        &json!({"ssh": {"host": "h", "username": "root", "password": "pw"}}),
    );
    let ssh = p.ssh.unwrap();
    assert_eq!(ssh.remote_host.as_deref(), Some("10.0.0.5"));
    assert_eq!(ssh.remote_port, Some(2375));
    // SSH 显式 socket 不被 host 覆盖
    let p = DockerParams::from_asset_parts(
        Some("/other.sock"),
        None,
        &json!({"ssh": {"host": "h", "username": "root", "password": "pw", "socket_path": "/explicit.sock"}}),
    );
    assert_eq!(p.ssh.unwrap().socket_path, "/explicit.sock");
    // 命名管道
    let p = DockerParams::from_asset_parts(Some(r"npipe:////./pipe/docker_engine"), None, &json!({}));
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
    let p = DockerParams::from_asset_parts(Some(r"\\.\pipe\docker_engine"), None, &json!({}));
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
    let p = DockerParams::from_asset_parts(
        None,
        None,
        &json!({"config": {"protocol": "命名管道", "socketPath": r"\\.\pipe\custom"}}),
    );
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
    let p = DockerParams::from_asset_parts(
        None,
        None,
        &json!({"config": {"protocol": "npipe"}}),
    );
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
    // unix socket / ssh:// host
    let p = DockerParams::from_asset_parts(Some("/tmp/docker.sock"), None, &json!({}));
    assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }));
    let p = DockerParams::from_asset_parts(Some("ssh://root@h:2222"), None, &json!({}));
    assert!(matches!(p.endpoint, DockerEndpoint::Ssh { .. }));
    // tcp 前缀/端口/https/2376
    let p = DockerParams::from_asset_parts(Some("tcp://127.0.0.1"), None, &json!({}));
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "127.0.0.1:2375".into() });
    assert!(p.tls.is_none());
    let p = DockerParams::from_asset_parts(Some("http://127.0.0.1:2375/"), None, &json!({}));
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "127.0.0.1:2375".into() });
    let p = DockerParams::from_asset_parts(Some("https://127.0.0.1"), None, &json!({}));
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "127.0.0.1:2376".into() });
    assert!(p.tls.is_some());
    let p = DockerParams::from_asset_parts(Some("127.0.0.1:2376"), Some(2375), &json!({}));
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "127.0.0.1:2376".into() });
    assert!(p.tls.is_some());
    let p = DockerParams::from_asset_parts(Some("127.0.0.1"), Some(9999), &json!({}));
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "127.0.0.1:9999".into() });
    // 无 host + config TCP 兜底 / 默认
    let p = DockerParams::from_asset_parts(
        None,
        Some(2375),
        &json!({"config": {"protocol": "TCP", "host": "10.0.0.9"}}),
    );
    assert_eq!(p.endpoint, DockerEndpoint::Tcp { addr: "10.0.0.9:2375".into() });
    let p = DockerParams::from_asset_parts(None, None, &json!({}));
    #[cfg(unix)]
    assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }));
    #[cfg(not(unix))]
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
    let p = DockerParams::from_asset_parts(Some("  "), None, &json!({}));
    #[cfg(unix)]
    assert!(matches!(p.endpoint, DockerEndpoint::UnixSocket { .. }));
    #[cfg(not(unix))]
    assert!(matches!(p.endpoint, DockerEndpoint::NamedPipe { .. }));
}

#[test]
fn cov_pure_misc() {
    // RegistryAuth
    assert!(RegistryAuth::default().to_credentials().is_none());
    let auth = RegistryAuth {
        username: Some(" u ".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    assert!(auth.to_credentials().is_some());
    let auth = RegistryAuth {
        identity_token: Some("tok".into()),
        ..Default::default()
    };
    assert!(auth.to_credentials().is_some());
    let auth = RegistryAuth {
        username: Some("  ".into()),
        ..Default::default()
    };
    assert!(auth.to_credentials().is_none());
    // parse_port_mapping / split_image_ref / check_*
    assert_eq!(parse_port_mapping("8080:80/sctp").unwrap().0, "80/sctp");
    assert!(parse_port_mapping("1:2:3:4").is_err());
    assert!(parse_port_mapping("8080:0").is_err());
    assert_eq!(split_image_ref(" nginx:1.0 "), ("nginx".into(), "1.0".into()));
    assert!(check_image_ref("").is_err());
    assert!(check_image_ref("a b").is_err());
    assert!(check_image_ref("nginx").is_ok());
    assert!(check_id("").is_err());
    assert!(check_id("abc").is_ok());
    assert!(check_resource_name("ab", "卷").is_ok());
    assert!(check_resource_name("a", "卷").is_err());
    assert!(check_resource_name("-ab", "卷").is_err());
    assert!(check_resource_name("a b", "卷").is_err());
    // progress 纯函数
    assert!(!cancelled(&None));
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(cancelled(&Some(flag)));
    assert!(cancel_error("拉取").to_string().contains("已取消"));
    crate::progress::emit(&None, TaskProgress::default());
    let mut agg = LayerAggregator::default();
    assert_eq!(agg.update("", "Pulling", 0, 0), (0, 0, 0, 0));
    agg.update("a", "Downloading", 50, 100);
    let (cur, tot, done, total) = agg.update("a", "Downloading", 30, 0);
    assert_eq!((cur, tot, done, total), (50, 100, 0, 1));
    let (_, _, done, _) = agg.update("b", "Already exists", 0, 0);
    assert_eq!(done, 1);
    let opts = LogStreamOptions::default();
    assert!(opts.stdout && opts.stderr);
    let opts: LogStreamOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(opts.tail, "");
    // proxy base64
    assert_eq!(crate::proxy::base64_encode(b""), "");
    assert_eq!(crate::proxy::base64_encode(b"f"), "Zg==");
    assert_eq!(crate::proxy::base64_encode(b"fo"), "Zm8=");
    assert_eq!(crate::proxy::base64_encode(b"foo"), "Zm9v");
}

#[test]
fn cov_pure_advanced_compose() {
    // docker_target_label 全端点
    let mut p = DockerParams::default();
    #[cfg(unix)]
    assert!(docker_target_label(&p).contains("Unix Socket"));
    #[cfg(not(unix))]
    assert!(docker_target_label(&p).contains("命名管道"));
    p.endpoint = DockerEndpoint::Tcp { addr: "h:2375".into() };
    assert!(docker_target_label(&p).contains("TCP"));
    p.endpoint = DockerEndpoint::NamedPipe { path: "pipe".into() };
    assert!(docker_target_label(&p).contains("命名管道"));
    p.endpoint = DockerEndpoint::Ssh { addr: "ssh://root@h".into() };
    assert!(docker_target_label(&p).contains("SSH"));
    p.ssh = Some(DockerSshParams {
        host: "h".into(),
        username: "root".into(),
        ..Default::default()
    });
    assert!(docker_target_label(&p).contains("SSH 跳板"));
    // check_compose_binding
    let binding = ComposeBinding::default();
    assert!(check_compose_binding(&binding, "a").is_err());
    let binding = ComposeBinding {
        asset_id: "a".into(),
        asset_name: "prod".into(),
        target_label: "远程".into(),
        ..Default::default()
    };
    assert!(check_compose_binding(&binding, "a").is_ok());
    assert!(check_compose_binding(&binding, "b").is_err());
    // parse_compose_project
    let (name, services) = parse_compose_project(
        "name: 'myproj'\nservices:\n  web:\n    image: nginx\n  db:\n    image: pg\n  # comment:\nvolumes:\n  data:\n",
    );
    assert_eq!(name, "myproj");
    assert_eq!(services, vec!["web", "db"]);
    let (name, services) = parse_compose_project("");
    assert!(name.is_empty() && services.is_empty());
    // snapshot_from_inspect 全字段
    let inspect = json!({
        "Id": "abc", "Name": "/web", "Image": "sha256:x",
        "Config": {"Image": "nginx:latest", "Env": ["A=1", 2], "Cmd": ["nginx"],
                   "Labels": {"k": "v", "bad": 1}},
        "HostConfig": {
            "PortBindings": {
                "80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "8080"}, {"HostIp": "", "HostPort": ""}],
                "443": [{"HostIp": "127.0.0.1", "HostPort": "8443"}],
                "53/udp": "not-array"
            },
            "Binds": ["data:/data:ro"],
            "RestartPolicy": {"Name": "always"},
            "Memory": 1024, "NanoCpus": 2000000000i64, "CpuShares": 512
        }
    });
    let snap = snapshot_from_inspect(&inspect);
    assert_eq!(snap.name, "web");
    assert_eq!(snap.ports, vec!["127.0.0.1:8443:443/tcp", "8080:80/tcp"]);
    assert_eq!(snap.env, vec!["A=1"]);
    assert_eq!(snap.labels.get("k").map(|s| s.as_str()), Some("v"));
    let snap = snapshot_from_inspect(&json!({}));
    assert_eq!(snap.restart_policy, "no");
    // container_update_diff
    let old = ContainerSnapshot {
        image: "nginx:1".into(),
        image_id: "sha256:old".into(),
        ..Default::default()
    };
    assert_eq!(container_update_diff(&old, "nginx:2", "sha256:new").len(), 2);
    assert_eq!(container_update_diff(&old, "nginx:1", "").len(), 1);
    assert_eq!(container_update_diff(&old, "nginx:1", "sha256:old").len(), 1);
    // ResourceLimits
    assert!(ResourceLimits::default().validate().is_ok());
    for limits in [
        ResourceLimits { memory_bytes: -1, ..Default::default() },
        ResourceLimits { memory_bytes: 1024, ..Default::default() },
        ResourceLimits { cpus: -1.0, ..Default::default() },
        ResourceLimits { cpus: 300.0, ..Default::default() },
        ResourceLimits { restart_policy: "weird".into(), ..Default::default() },
    ] {
        assert!(limits.validate().is_err());
    }
    assert_eq!(ResourceLimits { cpus: 1.5, ..Default::default() }.nano_cpus(), 1_500_000_000);
    // topology
    let graph = build_topology(&json!([
        {"Id": "abc1234567890", "Names": ["/web"], "Image": "nginx", "State": "running",
         "Labels": {"com.docker.compose.project": "proj", "com.docker.compose.service": "web"},
         "Ports": [{"PublicPort": 8080, "PrivatePort": 80, "Type": "tcp"}, {"PrivatePort": 443}],
         "NetworkSettings": {"Networks": {"bridge": {}, "appnet": {}}},
         "Mounts": [{"Name": "data", "Destination": "/data"}, {"Source": "/host/dir", "Destination": "/mnt"}, {"Destination": "/none"}]},
        {"Id": "def", "Names": [], "Image": "pg", "State": "exited"}
    ]));
    assert!(graph.nodes.iter().any(|n| n.kind == "compose_service"));
    assert!(graph.nodes.iter().any(|n| n.kind == "port"));
    assert!(graph.nodes.iter().any(|n| n.kind == "network"));
    assert!(graph.nodes.iter().any(|n| n.kind == "volume"));
    assert!(graph.nodes.iter().any(|n| n.kind == "bind"));
    assert!(!topology_impact(&graph, "container:abc123456789").is_empty());
    assert!(!topology_impact(&graph, "volume:data").is_empty());
    assert!(topology_impact(&graph, "nope").is_empty());
    assert!(build_topology(&json!({})).nodes.is_empty());
    // tar pack/list 含目录/长名/坏数据
    let tar = tar_pack(&[
        ("a.txt".into(), b"hello".to_vec()),
        ("dir/b.txt".into(), vec![0u8; 600]),
    ]);
    let list = tar_list(&tar);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], ("a.txt".into(), 5, false));
    assert!(tar_list(&[]).is_empty());
    assert!(tar_list(&[0u8; 512]).is_empty());
    let mut dir_tar = tar_pack(&[("mydir/".into(), Vec::new())]);
    dir_tar[156] = b'5';
    assert!(tar_list(&dir_tar)[0].2);
    // compose 文件读写错误分支
    assert!(resolve_compose_file("/tmp/lmdesk-no-compose-xyz").is_err());
    assert!(read_compose_file("").is_err());
    assert!(read_compose_file("/tmp/lmdesk-no-compose.yml").is_err());
    assert!(write_compose_file("", "x").is_err());
    let dir = tmp_dir("compose");
    assert!(write_compose_file(&dir.to_string_lossy(), "x").is_err());
    assert!(write_compose_file(&dir.join("nope/docker-compose.yml").to_string_lossy(), "x").is_err());
    write_compose_file(&dir.join("docker-compose.yml").to_string_lossy(), "services: {}\n").unwrap();
    assert!(read_compose_file(&dir.to_string_lossy()).unwrap().contains("services"));
    assert!(read_compose_file(&dir.join("docker-compose.yml").to_string_lossy()).is_ok());
    let empty = tmp_dir("compose-empty");
    assert!(read_compose_file(&empty.to_string_lossy()).is_err());
    // compose_args 错误分支
    let file = dir.join("docker-compose.yml").to_string_lossy().into_owned();
    let base = ComposeParams { compose_file: file.clone(), ..Default::default() };
    for (mutate, action) in [
        (|p: &mut ComposeParams| p.context = Some("-bad".into()), ComposeAction::Up),
        (|p: &mut ComposeParams| p.docker_host = Some("a b".into()), ComposeAction::Up),
        (|p: &mut ComposeParams| p.project_name = Some("-bad".into()), ComposeAction::Up),
        (|p: &mut ComposeParams| p.project_directory = Some(" ".into()), ComposeAction::Up),
        (|p: &mut ComposeParams| p.env_file = Some("/tmp/no-env".into()), ComposeAction::Up),
        (|p: &mut ComposeParams| p.profiles = vec!["-bad".into()], ComposeAction::Up),
        (|p: &mut ComposeParams| p.build_policy = "weird".into(), ComposeAction::Up),
        (|p: &mut ComposeParams| p.pull_policy = "weird".into(), ComposeAction::Up),
        (|p: &mut ComposeParams| p.pull_policy = "weird".into(), ComposeAction::Pull),
        (|p: &mut ComposeParams| p.pull_policy = "weird".into(), ComposeAction::Build),
        (|p: &mut ComposeParams| p.remove_images = "weird".into(), ComposeAction::Down),
        (|p: &mut ComposeParams| p.services = vec!["-bad".into()], ComposeAction::Up),
        (|p: &mut ComposeParams| p.extra_files = vec!["/tmp/no-compose.yml".into()], ComposeAction::Up),
    ] as [(fn(&mut ComposeParams), ComposeAction); 13] {
        let mut p = base.clone();
        mutate(&mut p);
        assert!(compose_args(&p, action).is_err());
    }
    // compose_args 各 action 选项
    let mut p = base.clone();
    p.detach = false;
    p.build_policy = "never".into();
    p.pull_policy = "never".into();
    p.timeout_secs = Some(30);
    let args = compose_args(&p, ComposeAction::Up).unwrap();
    assert!(args.contains(&"--no-build".into()));
    assert!(args.contains(&"--timeout".into()));
    let mut p = base.clone();
    p.remove_volumes = true;
    p.remove_images = "all".into();
    p.remove_orphans = true;
    p.timeout_secs = Some(10);
    let args = compose_args(&p, ComposeAction::Down).unwrap();
    assert!(args.contains(&"-v".into()) && args.contains(&"--rmi".into()));
    let mut p = base.clone();
    p.log_follow = true;
    p.log_tail = Some(0);
    p.log_since = "10m".into();
    let args = compose_args(&p, ComposeAction::Logs).unwrap();
    assert!(args.contains(&"all".into()) && args.contains(&"--since".into()));
    let mut p = base.clone();
    p.log_tail = Some(50);
    assert!(compose_args(&p, ComposeAction::Logs).unwrap().contains(&"50".into()));
    for action in [ComposeAction::Ps, ComposeAction::Restart, ComposeAction::Stop, ComposeAction::Start, ComposeAction::Config] {
        assert!(compose_args(&base, action).is_ok());
    }
    let mut p = base.clone();
    p.pull_policy = "missing".into();
    assert!(compose_args(&p, ComposeAction::Pull).unwrap().contains(&"--policy".into()));
    p.pull_policy = "always".into();
    assert!(compose_args(&p, ComposeAction::Build).unwrap().contains(&"--pull".into()));
    // compose_project_name
    let mut p = base.clone();
    p.project_name = Some(" demo ".into());
    assert_eq!(compose_project_name(&p), "demo");
    p.project_name = None;
    assert!(!compose_project_name(&p).is_empty());
    let p = ComposeParams { compose_file: "/tmp/My Proj/docker-compose.yml".into(), ..Default::default() };
    assert_eq!(compose_project_name(&p), "my-proj");
}


use std::collections::HashMap as StdMap;
use std::io::{Read, Write};
use std::sync::{Arc as StdArc, Mutex as StdMutex};

// —— 以下为按主题拆分出的子模块 ——
mod mock_daemon;
#[allow(unused_imports)] use mock_daemon::*;
mod connect_proxy;
#[allow(unused_imports)] use connect_proxy::*;
