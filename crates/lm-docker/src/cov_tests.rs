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
    assert!(if cfg!(windows) { matches!(DockerEndpoint::default(), DockerEndpoint::NamedPipe { .. }) } else { matches!(DockerEndpoint::default(), DockerEndpoint::UnixSocket { .. }) });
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
    assert!(if cfg!(windows) {
        matches!(p.endpoint, DockerEndpoint::NamedPipe { .. })
    } else {
        matches!(p.endpoint, DockerEndpoint::UnixSocket { .. })
    });
    let p = DockerParams::from_asset_parts(Some("  "), None, &json!({}));
    assert!(if cfg!(windows) {
        matches!(p.endpoint, DockerEndpoint::NamedPipe { .. })
    } else {
        matches!(p.endpoint, DockerEndpoint::UnixSocket { .. })
    });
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
    emit(&None, TaskProgress::default());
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
    assert!(docker_target_label(&p).contains(if cfg!(windows) { "命名管道" } else { "Unix Socket" }));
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

// ---------------------------------------------------------------------------
// mock Docker daemon（std 线程，单请求一连接）
// ---------------------------------------------------------------------------

use std::collections::HashMap as StdMap;
use std::io::{Read, Write};
use std::sync::{Arc as StdArc, Mutex as StdMutex};

#[derive(Default, Clone)]
struct MockCfg {
    mountpoint: String,
    load_error: bool,
    stats_mode: u8, // 0 正常 1 空流 2 慢
    pull_empty: bool,
}

#[derive(Default)]
struct MockState {
    inspect_counts: StdMap<String, usize>,
    /// exec id -> create 请求体。真实 Docker API 里命令（Cmd）只在
    /// POST /containers/{id}/exec 的请求体里，start 请求体只有
    /// Detach/Tty，mock 必须按 id 记住命令才能在 start 时回对应输出。
    exec_cmds: StdMap<String, String>,
    exec_seq: usize,
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 0, 0, 0];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn http_resp(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

fn json_resp(status: u16, body: &str) -> Vec<u8> {
    http_resp(status, "application/json", body.as_bytes())
}

const CONTAINER_INSPECT: &str = r#"{"Id":"abc123","Created":"2023-11-14T22:13:20Z","Path":"nginx","Args":[],"State":{"Status":"running","Running":true,"Pid":123,"ExitCode":0,"Health":{"Status":"healthy"}},"Image":"sha256:old","Name":"/web","Config":{"Hostname":"abc","Image":"nginx:1","Env":["A=1"],"Cmd":["nginx"],"Labels":{}},"HostConfig":{"PortBindings":{"80/tcp":[{"HostIp":"","HostPort":"8080"}]},"Binds":["data:/data:ro"],"RestartPolicy":{"Name":"always"},"Memory":1073741824,"NanoCpus":1500000000,"CpuShares":512},"NetworkSettings":{}}"#;

fn mock_route(
    cfg: &MockCfg,
    state: &StdMutex<MockState>,
    method: &str,
    route: &str,
    query: &str,
    body: &str,
) -> Vec<u8> {
    let seg: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    match (method, seg.as_slice()) {
        ("GET", ["_ping"]) => http_resp(200, "text/plain", b"OK"),
        ("GET", ["version"]) => json_resp(200, r#"{"Version":"24.0.0","ApiVersion":"1.44","Os":"linux","Arch":"amd64"}"#),
        ("GET", ["containers", "json"]) => {
            if query.contains("label") {
                json_resp(200, r#"[{"Id":"helper1","Names":["/helper"],"Image":"busybox","State":"running","Labels":{"lmdesk.helper":"volume"},"Mounts":[]},{"Id":"helper2","Names":["/helper2"],"Image":"busybox","State":"exited","Labels":{"lmdesk.helper":"volume"},"Mounts":[]}]"#)
            } else {
                json_resp(200, r#"[
                  {"Id":"abc1234567890","Names":["/web"],"Image":"nginx:1","State":"running","Status":"Up","Ports":[{"PublicPort":8080,"PrivatePort":80,"Type":"tcp"}],"Labels":{"com.docker.compose.project":"proj","com.docker.compose.service":"web"},"NetworkSettings":{"Networks":{"bridge":{}}},"Mounts":[{"Name":"data","Destination":"/data"}]},
                  {"Id":"def456","Names":["/db"],"Image":"pg","State":"exited","Status":"Exited","Ports":[],"Labels":{},"Mounts":[{"Source":"/host/dir","Destination":"/mnt"}]}
                ]"#)
            }
        }
        ("GET", ["images", "json"]) => json_resp(200, r#"[{"Id":"sha256:img1","RepoTags":["nginx:latest"],"Created":1700000000,"Size":123}]"#),
        ("POST", ["images", "create"]) => {
            if query.contains("errpull") {
                json_resp(200, "{\"status\":\"Pulling\",\"id\":\"layer1\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"error\":\"pull failed\"}\n")
            } else if cfg.pull_empty {
                json_resp(200, "")
            } else {
                json_resp(200, "{\"status\":\"Downloading\",\"id\":\"layer1\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"status\":\"Pull complete\",\"id\":\"layer1\",\"progressDetail\":{\"current\":100,\"total\":100}}\n{\"status\":\"Download complete\"}\n")
            }
        }
        ("POST", ["commit"]) => json_resp(201, r#"{"ID":"sha256:committed1"}"#),
        ("POST", ["containers", "create"]) => {
            if body.contains("failcreate") {
                json_resp(500, r#"{"message":"create failed"}"#)
            } else if body.contains("badhealth") {
                json_resp(201, r#"{"Id":"unhealthy1","Warnings":[]}"#)
            } else if body.contains("exitedimg") {
                json_resp(201, r#"{"Id":"exited1","Warnings":[]}"#)
            } else if body.contains("startingimg") {
                json_resp(201, r#"{"Id":"starting1","Warnings":[]}"#)
            } else {
                json_resp(201, r#"{"Id":"newcontainer1","Warnings":["warn"]}"#)
            }
        }
        ("POST", ["images", "prune"]) => json_resp(200, r#"{"ImagesDeleted":[],"SpaceReclaimed":1}"#),
        ("POST", ["volumes", "prune"]) => json_resp(200, r#"{"VolumesDeleted":[],"SpaceReclaimed":2}"#),
        ("POST", ["images", "load"]) => {
            if cfg.load_error {
                json_resp(200, "{\"error\":\"load failed\"}\n")
            } else {
                json_resp(200, "{\"stream\":\"Loaded image: nginx:latest\\n\",\"status\":\"ok\",\"id\":\"sha256:x\"}\n")
            }
        }
        ("POST", ["build"]) => {
            if query.contains("badbuild") {
                json_resp(200, "{\"stream\":\"Step 1/2\\n\"}\n{\"error\":\"build failed\"}\n")
            } else {
                json_resp(200, "{\"stream\":\"Step 1/2 : FROM busybox\\n\"}\n{\"stream\":\"Successfully built abc\\n\"}\n{\"aux\":{\"ID\":\"sha256:built1\"}}\n")
            }
        }
        ("POST", ["networks", "create"]) => json_resp(201, r#"{"Id":"net-new","Warning":""}"#),
        ("GET", ["networks"]) => json_resp(200, r#"[{"Id":"net1","Name":"bridge","Driver":"bridge","Scope":"local"}]"#),
        // 真实 Docker API 的 Volume 恒带 Labels/Options（无值时为 null，
        // bollard 以 deserialize_nonoptional_map 必填接收，缺字段直接
        // 反序列化失败），mock 必须带上，不能省。
        ("GET", ["volumes"]) => json_resp(200, r#"{"Volumes":[{"Name":"data","Driver":"local","Mountpoint":"/nonexistent/data","Scope":"local","Labels":{},"Options":{}}],"Warnings":[]}"#),
        ("POST", ["volumes", "create"]) => json_resp(201, r#"{"Name":"newvol","Driver":"local","Mountpoint":"/nonexistent/newvol","Scope":"local","Labels":{},"Options":{}}"#),
        ("GET", ["volumes", name]) => {
            if *name == "localvol" {
                json_resp(200, &format!(r#"{{"Name":"localvol","Driver":"local","Mountpoint":"{}","Scope":"local","Labels":{{}},"Options":{{}}}}"#, cfg.mountpoint.replace('\\', "\\\\")))
            } else if matches!(*name, "data" | "existingvol" | "orphanvol") {
                json_resp(200, &format!(r#"{{"Name":"{name}","Driver":"local","Mountpoint":"/nonexistent-lmdesk/{name}","Scope":"local","Labels":{{}},"Options":{{}}}}"#))
            } else {
                json_resp(404, r#"{"message":"no such volume"}"#)
            }
        }
        ("GET", ["images", rest @ ..]) if rest.last() == Some(&"json") => {
            json_resp(200, r#"{"Id":"sha256:newimage","RepoTags":["nginx:2"]}"#)
        }
        ("GET", ["images", rest @ ..]) if rest.last() == Some(&"get") => {
            http_resp(200, "application/x-tar", b"FAKE-TAR-CONTENT")
        }
        ("POST", ["images", rest @ ..]) if rest.last() == Some(&"tag") => {
            http_resp(201, "text/plain", b"")
        }
        ("POST", ["images", rest @ ..]) if rest.last() == Some(&"push") => {
            if route.contains("errpush") {
                json_resp(200, "{\"status\":\"layer1: Pushing\",\"progressDetail\":{\"current\":10,\"total\":100}}\n{\"error\":\"push failed\"}\n")
            } else {
                json_resp(200, "{\"status\":\"layer1: Pushing\",\"progressDetail\":{\"current\":50,\"total\":100}}\n{\"status\":\"latest: digest: sha256:abc size: 123\"}\n")
            }
        }
        ("DELETE", ["images", ..]) => json_resp(200, r#"[{"Deleted":"sha256:img1"}]"#),
        ("GET", ["containers", id, "json"]) => {
            let mut st = state.lock().unwrap();
            let count = st.inspect_counts.entry(id.to_string()).or_insert(0);
            *count += 1;
            let count = *count;
            drop(st);
            match *id {
                "unhealthy1" => json_resp(200, &CONTAINER_INSPECT.replace("\"healthy\"", "\"unhealthy\"")),
                "exited1" => json_resp(200, &CONTAINER_INSPECT.replace("\"Running\":true", "\"Running\":false")),
                "starting1" if count < 2 => {
                    json_resp(200, &CONTAINER_INSPECT.replace("\"healthy\"", "\"starting\""))
                }
                "missing" => json_resp(404, r#"{"message":"No such container: missing"}"#),
                _ => json_resp(200, CONTAINER_INSPECT),
            }
        }
        ("GET", ["containers", _, "logs"]) => {
            let mut payload = frame(1, b"2023-11-14T22:13:20.000000000Z log-line-1\n2023-11-14T22:13:21.000000000Z ERROR something\nplain line\n");
            payload.extend(frame(2, b"2023-11-14T22:13:22.000000000Z log-err\n"));
            http_resp(200, "application/vnd.docker.raw-stream", &payload)
        }
        ("GET", ["containers", _, "stats"]) => match cfg.stats_mode {
            1 => http_resp(200, "application/json", b""),
            2 => {
                std::thread::sleep(std::time::Duration::from_secs(3));
                json_resp(200, r#"{"read":"2023-11-14T22:13:20Z","cpu_stats":{},"memory_stats":{"usage":1}}"#)
            }
            _ => json_resp(200, r#"{"read":"2023-11-14T22:13:20Z","preread":"2023-11-14T22:13:19Z","pids_stats":{"current":5},"cpu_stats":{"cpu_usage":{"total_usage":2000000},"system_cpu_usage":100000000,"online_cpus":2},"precpu_stats":{"cpu_usage":{"total_usage":1000000},"system_cpu_usage":90000000,"online_cpus":2},"memory_stats":{"usage":1048576,"limit":1073741824},"networks":{},"blkio_stats":{}}"#),
        },
        ("GET", ["containers", _, "archive"]) => {
            let tar = tar_pack(&[("file.txt".into(), b"hello".to_vec()), ("dir/inner.txt".into(), b"world".to_vec())]);
            http_resp(200, "application/x-tar", &tar)
        }
        ("PUT", ["containers", _, "archive"]) => http_resp(200, "text/plain", b""),
        ("POST", ["containers", _, "exec"]) => {
            let mut st = state.lock().unwrap();
            st.exec_seq += 1;
            let id = format!("exec-{}", st.exec_seq);
            st.exec_cmds.insert(id.clone(), body.to_string());
            json_resp(201, &format!(r#"{{"Id":"{id}"}}"#))
        }
        ("POST", ["containers", _, "rename"]) => {
            if query.contains("taken") {
                json_resp(409, r#"{"message":"name already in use"}"#)
            } else {
                http_resp(204, "text/plain", b"")
            }
        }
        ("POST", ["containers", _, "update"]) => json_resp(200, r#"{"Warnings":[]}"#),
        ("POST", ["exec", _, "resize"]) => http_resp(200, "text/plain", b""),
        ("POST", ["containers", id, _]) => {
            if *id == "missing" {
                json_resp(404, r#"{"message":"No such container: missing"}"#)
            } else {
                http_resp(204, "text/plain", b"")
            }
        }
        ("DELETE", _) => http_resp(204, "text/plain", b""),
        _ => json_resp(404, r#"{"message":"mock: unknown route"}"#),
    }
}

fn spawn_mock(cfg: MockCfg) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = StdArc::new(cfg);
    let state = StdArc::new(StdMutex::new(MockState::default()));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let cfg = cfg.clone();
            let state = state.clone();
            std::thread::spawn(move || {
                let mut buf: Vec<u8> = Vec::new();
                let mut chunk = [0u8; 8192];
                let header_end = loop {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        }
                    }
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                if head.to_lowercase().contains("expect: 100-continue") {
                    let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                }
                let mut parts = head.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let raw_path = parts.next().unwrap_or("").to_string();
                let (path, query) = match raw_path.split_once('?') {
                    Some((p, q)) => (p.to_string(), q.to_string()),
                    None => (raw_path.clone(), String::new()),
                };
                let content_length: usize = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_length {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                if head.to_lowercase().contains("transfer-encoding: chunked") {
                    while !buf.windows(7).any(|w| w == b"\r\n0\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                        if buf.len() > 2_000_000 {
                            break;
                        }
                    }
                }
                let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
                let route = {
                    let trimmed = path.trim_start_matches('/');
                    match trimmed.split_once('/') {
                        Some((ver, rest))
                            if ver.len() > 1
                                && ver.starts_with('v')
                                && ver[1..].chars().all(|c| c.is_ascii_digit() || c == '.') =>
                        {
                            format!("/{rest}")
                        }
                        _ => path.clone(),
                    }
                };
                if method == "POST" && route.starts_with("/exec/") && route.ends_with("/start") {
                    let tty = body.contains("\"Tty\":true") || body.contains("\"tty\":true");
                    // 命令在 create 请求体里（见 MockState::exec_cmds），
                    // start 请求体只有 Detach/Tty，按 exec id 取回命令。
                    let exec_id = route
                        .trim_start_matches("/exec/")
                        .trim_end_matches("/start");
                    let cmd = state
                        .lock()
                        .unwrap()
                        .exec_cmds
                        .get(exec_id)
                        .cloned()
                        .unwrap_or_default();
                    let _ = stream.write_all(
                        b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n",
                    );
                    if tty {
                        let _ = stream.write_all(b"tty-out\n");
                        let mut sink = [0u8; 1024];
                        loop {
                            match stream.read(&mut sink) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {}
                            }
                        }
                    } else if cmd.contains("find") && cmd.contains("print0") {
                        let payload = frame(1, b"./a.txt\0./subdir\0");
                        let _ = stream.write_all(&payload);
                    } else if cmd.contains("stat -c") {
                        // 完整四字段分帧发送（应被合并读出）
                        let mut out = frame(1, b"a.txt\0f\0");
                        out.extend(frame(1, b"5\0"));
                        out.extend(frame(1, b"1700000000\0"));
                        out.extend(frame(1, b"subdir\0d\0"));
                        out.extend(frame(1, b"4096\0"));
                        out.extend(frame(1, b"1700000001\0"));
                        let _ = stream.write_all(&out);
                    } else {
                        let mut out = frame(1, b"exec-stdout\n");
                        out.extend(frame(2, b"exec-stderr\n"));
                        let _ = stream.write_all(&out);
                    }
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
                let response = mock_route(&cfg, &state, &method, &route, &query, &body);
                let _ = stream.write_all(&response);
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    addr
}

async fn mock_client(cfg: MockCfg) -> DockerClient {
    let addr = spawn_mock(cfg);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 5,
        ..Default::default()
    };
    DockerClient::connect(&params).await.unwrap()
}

#[tokio::test]
async fn cov_mock_advanced() {
    let dir = tmp_dir("advanced");
    let mountpoint = dir.join("vol");
    std::fs::create_dir_all(mountpoint.join("subdir")).unwrap();
    std::fs::write(mountpoint.join("a.txt"), b"hi").unwrap();
    std::fs::write(mountpoint.join("subdir/b.txt"), b"yo").unwrap();
    let client = mock_client(MockCfg {
        mountpoint: mountpoint.to_string_lossy().into_owned(),
        ..Default::default()
    })
    .await;
    // update_resources 全重启策略
    for policy in ["", "no", "always", "unless-stopped", "on-failure"] {
        let limits = ResourceLimits {
            memory_bytes: 1073741824,
            cpus: 1.5,
            cpu_shares: 512,
            restart_policy: policy.into(),
        };
        let r = client.update_resources("abc123", &limits).await.unwrap();
        assert_eq!(r["verified"], json!(true), "{policy}");
    }
    assert!(client.update_resources("", &ResourceLimits::default()).await.is_err());
    assert!(client
        .update_resources("abc123", &ResourceLimits { memory_bytes: 1, ..Default::default() })
        .await
        .is_err());
    // inspect_image_id
    assert_eq!(client.inspect_image_id("nginx:2").await.unwrap(), "sha256:newimage");
    assert!(client.inspect_image_id("").await.is_err());
    // update_container_recoverable 成功（starting→healthy）
    let r = client.update_container_recoverable("abc123", "startingimg:2", 5).await.unwrap();
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(r["new_container_id"], json!("starting1"));
    // 健康检查失败回滚
    let r = client.update_container_recoverable("abc123", "badhealth:2", 1).await.unwrap();
    assert_eq!(r["ok"], json!(false));
    assert_eq!(r["rolled_back"], json!(true));
    // 新容器已退出回滚
    let r = client.update_container_recoverable("abc123", "exitedimg:2", 1).await.unwrap();
    assert_eq!(r["ok"], json!(false));
    // 重建失败恢复
    assert!(client.update_container_recoverable("abc123", "failcreate:2", 1).await.is_err());
    // build
    let r = client.build_image("FROM busybox\n", "myimg:latest", &[("app.txt".into(), b"hi".to_vec())], None).await.unwrap();
    assert_eq!(r["image_id"], json!("sha256:built1"));
    let auth = RegistryAuth {
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    let progress = StdArc::new(StdMutex::new(0usize));
    let progress2 = progress.clone();
    let r = client
        .build_image_progress(
            "FROM busybox\n",
            "myimg:latest",
            &[],
            Some(&auth),
            None,
            Some(StdArc::new(move |_| *progress2.lock().unwrap() += 1)),
        )
        .await
        .unwrap();
    assert!(r["log"].as_str().unwrap().contains("Successfully built"));
    assert!(*progress.lock().unwrap() > 0);
    assert!(client.build_image("", "myimg", &[], None).await.is_err());
    assert!(client.build_image("FROM x", "bad tag", &[], None).await.is_err());
    assert!(client
        .build_image("FROM x", "myimg", &[("../evil".into(), vec![])], None)
        .await
        .is_err());
    assert!(client.build_image("FROM x", "badbuild:latest", &[], None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .build_image_progress("FROM x", "myimg", &[], None, Some(cancel), None)
        .await
        .is_err());
    // container files/download/upload
    let r = client.container_files("abc123", "/data").await.unwrap();
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    assert!(client.container_files("abc123", "relative").await.is_err());
    assert!(client.container_files("", "/data").await.is_err());
    let local_tar = dir.join("download.tar");
    let n = client.container_download("abc123", "/data", &local_tar.to_string_lossy()).await.unwrap();
    assert!(n > 0);
    assert!(client.container_download("abc123", "relative", "/tmp/x.tar").await.is_err());
    let upload = dir.join("upload.txt");
    std::fs::write(&upload, b"upload-content").unwrap();
    let n = client.container_upload("abc123", &upload.to_string_lossy(), "/data").await.unwrap();
    assert_eq!(n, 14);
    assert!(client.container_upload("abc123", &upload.to_string_lossy(), "relative").await.is_err());
    assert!(client.container_upload("abc123", "/tmp/lmdesk-no-upload.txt", "/data").await.is_err());
    // multi logs
    let lines = client.multi_container_logs(&["abc123".into(), "def456".into()], "", "").await.unwrap();
    assert!(lines.len() >= 6);
    let lines = client.multi_container_logs(&["abc123".into()], "10", "error").await.unwrap();
    assert_eq!(lines.len(), 1);
    assert!(client.multi_container_logs(&[], "", "").await.is_err());
    assert!(client
        .multi_container_logs(&vec!["x".to_string(); 33], "", "")
        .await
        .is_err());
    assert!(client.multi_container_logs(&["".into()], "", "").await.is_err());
    // browse_volume 本地挂载点 / exec / helper
    let r = client.browse_volume("localvol", "").await.unwrap();
    assert_eq!(r["via"], json!("mountpoint"));
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    let r = client.browse_volume("localvol", "subdir").await.unwrap();
    assert_eq!(r["entries"].as_array().unwrap().len(), 1);
    let r = client.browse_volume("data", "").await.unwrap();
    assert!(r["via"].as_str().unwrap().starts_with("exec:"), "{r}");
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    let r = client.browse_volume("orphanvol", "").await.unwrap();
    assert_eq!(r["via"], json!("helper"), "{r}");
    assert!(client.browse_volume("data", "../etc").await.is_err());
    assert!(client.browse_volume("-bad", "").await.is_err());
    // list_dir_nul 空目录（exec 返回 find 结果恒定，这里只验正常路径已覆盖）
    let entries = client.list_dir_nul("abc123", "/data").await.unwrap();
    assert_eq!(entries.len(), 2);
    // volume backup/restore
    let backup = dir.join("backup.tar");
    let r = client.volume_backup("data", &backup.to_string_lossy(), "").await.unwrap();
    assert_eq!(r["entries"], json!(2));
    assert_eq!(r["in_use"], json!(["web"]));
    let backup2 = dir.join("backup2.tar");
    let progress = StdArc::new(StdMutex::new(0usize));
    let progress2 = progress.clone();
    client
        .volume_backup_progress(
            "orphanvol",
            &backup2.to_string_lossy(),
            "busybox:latest",
            None,
            Some(StdArc::new(move |_| *progress2.lock().unwrap() += 1)),
        )
        .await
        .unwrap();
    assert!(*progress.lock().unwrap() > 0);
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .volume_backup_progress("data", &dir.join("b3.tar").to_string_lossy(), "", Some(cancel), None)
        .await
        .is_err());
    assert!(client.volume_backup("-bad", "/tmp/x.tar", "").await.is_err());
    let r = client.volume_restore(&backup.to_string_lossy(), "restoredvol", "").await.unwrap();
    assert_eq!(r["verified"], json!(true), "{r}");
    assert!(client.volume_restore(&backup.to_string_lossy(), "existingvol", "").await.is_err());
    let empty_tar = dir.join("empty.tar");
    std::fs::write(&empty_tar, b"not a tar").unwrap();
    assert!(client.volume_restore(&empty_tar.to_string_lossy(), "newvol2", "").await.is_err());
    assert!(client.volume_restore("/tmp/lmdesk-no-backup.tar", "newvol2", "").await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .volume_restore_progress(&backup.to_string_lossy(), "restoredvol2", "", Some(cancel), None)
        .await
        .is_err());
    // helper / cleanup / topology
    let helper = client.create_volume_helper_opts("data", "", true).await.unwrap();
    assert_eq!(helper, "newcontainer1");
    assert!(client.create_volume_helper_opts("data", "bad image", false).await.is_err());
    assert_eq!(client.cleanup_volume_helpers().await.unwrap(), 2);
    let graph = client.topology().await.unwrap();
    assert!(graph.nodes.iter().any(|n| n.kind == "container"));
    // rename 错误映射
    client.rename_container("abc123", "web-2").await.unwrap();
    let err = client.rename_container("abc123", "taken-name").await.unwrap_err();
    assert!(err.to_string().contains("重命名容器失败"), "{err}");
    assert!(client.rename_container("", "web-2").await.is_err());
    assert!(client.rename_container("abc123", "-bad").await.is_err());
    // create_and_start 全重启策略 + 空项跳过
    for policy in ["no", "always", "on-failure", "weird", ""] {
        let created = client
            .create_and_start_container(&CreateContainerParams {
                image: "nginx:latest".into(),
                name: Some("  ".into()),
                ports: vec!["".into(), "8080:80".into()],
                env: vec!["".into(), "A=1".into()],
                volumes: vec!["".into()],
                command: vec![],
                restart_policy: Some(policy.into()),
            })
            .await
            .unwrap();
        assert_eq!(created["id"], json!("newcontainer1"));
    }
    assert!(client
        .create_and_start_container(&CreateContainerParams {
            image: "nginx".into(),
            env: vec!["=bad".into()],
            ..Default::default()
        })
        .await
        .is_err());
    assert!(client
        .create_and_start_container(&CreateContainerParams {
            image: "nginx".into(),
            volumes: vec!["onlyone".into()],
            ..Default::default()
        })
        .await
        .is_err());
    // commit/tag 空 tag
    let committed = client.commit_container("abc123", "repo/web", "", "", "", false).await.unwrap();
    assert_eq!(committed["image"], json!("repo/web:latest"));
    client.tag_image("nginx", "repo/nginx", "").await.unwrap();
    // export/import 错误路径
    assert!(client.export_image_to_file("", "/tmp/x.tar").await.is_err());
    assert!(client.export_image_to_file("nginx", "").await.is_err());
    assert!(client.export_image_to_file("nginx", "relative.tar").await.is_ok());
    let _ = std::fs::remove_file("relative.tar");
    assert!(client.import_image_from_file("").await.is_err());
}

#[tokio::test]
async fn cov_mock_progress() {
    let dir = tmp_dir("progress");
    let client = mock_client(MockCfg::default()).await;
    let progress = StdArc::new(StdMutex::new(Vec::new()));
    let p2 = progress.clone();
    let r = client
        .pull_image_progress(
            "nginx:latest",
            None,
            Some(StdArc::new(move |p: TaskProgress| p2.lock().unwrap().push(p.percent))),
        )
        .await
        .unwrap();
    assert_eq!(r["status"], json!("Download complete"));
    assert!(!progress.lock().unwrap().is_empty());
    assert!(client.pull_image_progress("errpull:latest", None, None).await.is_err());
    assert!(client.pull_image_progress("", None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client.pull_image_progress("nginx", Some(cancel), None).await.is_err());
    let r = client.push_image_progress("repo/nginx:v1", None, None, None).await.unwrap();
    assert!(r["status"].as_str().unwrap().contains("digest"));
    assert!(client.push_image_progress("errpush:v1", None, None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client.push_image_progress("repo/nginx", None, Some(cancel), None).await.is_err());
    // export progress
    let dest = dir.join("img.tar");
    let n = client.export_image_progress("nginx", &dest.to_string_lossy(), None, None).await.unwrap();
    assert_eq!(n, 16);
    assert!(dest.is_file());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    let dest2 = dir.join("img2.tar");
    assert!(client
        .export_image_progress("nginx", &dest2.to_string_lossy(), Some(cancel), None)
        .await
        .is_err());
    assert!(!dest2.exists());
    assert!(client.export_image_progress("", "/tmp/x.tar", None, None).await.is_err());
    assert!(client.export_image_progress("nginx", "", None, None).await.is_err());
    assert!(client
        .export_image_progress("nginx", "/nonexistent-dir-xyz/x.tar", None, None)
        .await
        .is_err());
    // import progress
    let r = client.import_image_progress(&dest.to_string_lossy(), None, None).await.unwrap();
    assert!(r["stream"].as_str().unwrap().contains("Loaded"));
    assert!(client.import_image_progress("/tmp/lmdesk-no-import.tar", None, None).await.is_err());
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(client
        .import_image_progress(&dest.to_string_lossy(), Some(cancel), None)
        .await
        .is_err());
    // logs stream
    let lines = StdArc::new(StdMutex::new(Vec::new()));
    let lines2 = lines.clone();
    let last_ts = client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions::default(),
            None,
            StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line))),
        )
        .await
        .unwrap();
    assert!(last_ts.contains('T'), "{last_ts}");
    assert!(lines.lock().unwrap().iter().any(|(k, _)| k == "stderr"));
    let lines = StdArc::new(StdMutex::new(Vec::new()));
    let lines2 = lines.clone();
    client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions { keyword: "error".into(), tail: "".into(), ..Default::default() },
            None,
            StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line))),
        )
        .await
        .unwrap();
    assert_eq!(lines.lock().unwrap().len(), 1);
    let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
    let last_ts = client
        .container_logs_stream(
            "abc123",
            &LogStreamOptions { follow: true, ..Default::default() },
            Some(cancel),
            StdArc::new(|_, _| {}),
        )
        .await
        .unwrap();
    assert!(last_ts.is_empty());
    assert!(client
        .container_logs_stream("", &LogStreamOptions::default(), None, StdArc::new(|_, _| {}))
        .await
        .is_err());
    // pull 空流
    let client = mock_client(MockCfg { pull_empty: true, ..Default::default() }).await;
    assert_eq!(client.pull_image("nginx").await.unwrap(), serde_json::Value::Null);
    // import 错误流
    let client = mock_client(MockCfg { load_error: true, ..Default::default() }).await;
    assert!(client.import_image_progress(&dest.to_string_lossy(), None, None).await.is_err());
    // stats 空流/超时
    let client = mock_client(MockCfg { stats_mode: 1, ..Default::default() }).await;
    assert!(client.container_stats("abc123").await.is_err());
    let addr = spawn_mock(MockCfg { stats_mode: 2, ..Default::default() });
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 1,
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert!(client.container_stats("abc123").await.is_err());
}

// ---------------------------------------------------------------------------
// 连接分支 / 代理 / compose CLI
// ---------------------------------------------------------------------------

fn write_cert_files(dir: &Path) -> (String, String, String, String) {
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let key2 = dir.join("key2.pem");
    std::fs::write(&ca, TEST_CERT_PEM).unwrap();
    std::fs::write(&cert, TEST_CERT_PEM).unwrap();
    std::fs::write(&key, TEST_KEY_PEM).unwrap();
    std::fs::write(&key2, TEST_KEY2_PEM).unwrap();
    (
        ca.to_string_lossy().into_owned(),
        cert.to_string_lossy().into_owned(),
        key.to_string_lossy().into_owned(),
        key2.to_string_lossy().into_owned(),
    )
}

#[tokio::test]
async fn cov_connect_branches() {
    let dir = tmp_dir("unix");
    // Unix socket mock（Windows 无 Unix socket，跳过此段，其余分支照跑）
    #[cfg(unix)]
    {
    // macOS SUN_LEN 仅 104，temp_dir 路径太长，用 /tmp 短路径
    let sock = std::path::PathBuf::from(format!("/tmp/lmdk-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                );
            });
        }
    });
    let params = DockerParams {
        endpoint: DockerEndpoint::UnixSocket { path: sock.to_string_lossy().into_owned() },
        timeout_secs: 5,
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    }
    // Tcp 无端口默认 2375（本机无 daemon → ping 失败）
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: "127.0.0.1".into() },
        timeout_secs: 2,
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // https:// 前缀剥离 + TLS 直连（明文 mock 握手失败）
    let addr = spawn_mock(MockCfg::default());
    let (ca, cert, key, key2) = write_cert_files(&dir);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: format!("https://{addr}") },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: Some(ca.clone()),
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: true,
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // TLS 构建失败：证书文件是垃圾（validate 先拦 PEM 标记，用带标记的垃圾）
    let bad = dir.join("bad.pem");
    std::fs::write(&bad, "-----BEGIN CERTIFICATE-----\nnot-base64!!!\n-----END CERTIFICATE-----\n").unwrap();
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: Some(bad.to_string_lossy().into_owned()),
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: true,
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // 代理 bypass 直连
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 5,
        proxy: Some(DockerProxy {
            kind: "socks5".into(),
            host: "127.0.0.1".into(),
            port: 1,
            no_proxy: "127.0.0.1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    // TLS + 代理（verify=false）：连接构建成功，ping 经代理 TLS 到明文 mock 失败
    let (proxy_port, _target) = spawn_socks5_proxy(SocksMode::NoAuth);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 3,
        tls: Some(DockerTlsParams {
            ca_cert: None,
            client_cert: Some(cert.clone()),
            client_key: Some(key.clone()),
            verify: false,
        }),
        proxy: Some(DockerProxy {
            kind: "socks5".into(),
            host: "127.0.0.1".into(),
            port: proxy_port,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(DockerClient::connect(&params).await.is_err());
    // tls_client_config 错误分支（经 docker_via_proxy_tls 触发）
    let proxy = DockerProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port: proxy_port,
        ..Default::default()
    };
    for tls in [
        DockerTlsParams { ca_cert: Some("/tmp/lmdesk-no-ca.pem".into()), client_cert: Some(cert.clone()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(bad.to_string_lossy().into_owned()), client_cert: Some(cert.clone()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some("/tmp/lmdesk-no-cert.pem".into()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(bad.to_string_lossy().into_owned()), client_key: Some(key.clone()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some("/tmp/lmdesk-no-key.pem".into()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some(bad.to_string_lossy().into_owned()), verify: true },
        DockerTlsParams { ca_cert: Some(ca.clone()), client_cert: Some(cert.clone()), client_key: Some(key2.clone()), verify: true },
    ] {
        assert!(
            crate::proxy::docker_via_proxy_tls(&proxy, "127.0.0.1", 2376, &tls, 3).is_err(),
            "{tls:?}"
        );
    }
    // 明文经 SOCKS5 代理转发连 mock
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr: addr.clone() },
        timeout_secs: 5,
        proxy: Some(proxy.clone()),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
    // 明文经 HTTP 代理转发
    let http_proxy_port = spawn_http_proxy(HttpProxyMode::Ok);
    let params = DockerParams {
        endpoint: DockerEndpoint::Tcp { addr },
        timeout_secs: 5,
        proxy: Some(DockerProxy {
            kind: "http".into(),
            host: "127.0.0.1".into(),
            port: http_proxy_port,
            username: Some("u".into()),
            password: Some("p".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let client = DockerClient::connect(&params).await.unwrap();
    assert_eq!(client.ping().await.unwrap(), "OK");
}

#[derive(Clone, Copy, PartialEq)]
enum SocksMode {
    NoAuth,
    Auth,
    AuthFail,
    Reject,
    RepFail,
    BadAtyp,
    Silent,
}

fn spawn_socks5_proxy(mode: SocksMode) -> (u16, StdArc<StdMutex<Option<(u8, String, u16)>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let target = StdArc::new(StdMutex::new(None));
    let target2 = target.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let target = target2.clone();
            std::thread::spawn(move || {
                if mode == SocksMode::Silent {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    return;
                }
                let mut head = [0u8; 2];
                if stream.read_exact(&mut head).is_err() {
                    return;
                }
                let nmethods = head[1] as usize;
                let mut methods = vec![0u8; nmethods];
                if stream.read_exact(&mut methods).is_err() {
                    return;
                }
                match mode {
                    SocksMode::Reject => {
                        let _ = stream.write_all(&[5, 0xff]);
                        return;
                    }
                    SocksMode::Auth | SocksMode::AuthFail => {
                        let _ = stream.write_all(&[5, 2]);
                        let mut auth_head = [0u8; 2];
                        if stream.read_exact(&mut auth_head).is_err() {
                            return;
                        }
                        let mut user = vec![0u8; auth_head[1] as usize];
                        let _ = stream.read_exact(&mut user);
                        let mut plen = [0u8; 1];
                        let _ = stream.read_exact(&mut plen);
                        let mut pass = vec![0u8; plen[0] as usize];
                        let _ = stream.read_exact(&mut pass);
                        let ok = mode == SocksMode::Auth && user == b"u" && pass == b"p";
                        let _ = stream.write_all(&[1, if ok { 0 } else { 1 }]);
                        if !ok {
                            return;
                        }
                    }
                    _ => {
                        let _ = stream.write_all(&[5, 0]);
                    }
                }
                let mut req = [0u8; 4];
                if stream.read_exact(&mut req).is_err() {
                    return;
                }
                let atyp = req[3];
                let host = match atyp {
                    1 => {
                        let mut ip = [0u8; 4];
                        let _ = stream.read_exact(&mut ip);
                        std::net::Ipv4Addr::from(ip).to_string()
                    }
                    4 => {
                        let mut ip = [0u8; 16];
                        let _ = stream.read_exact(&mut ip);
                        std::net::Ipv6Addr::from(ip).to_string()
                    }
                    3 => {
                        let mut len = [0u8; 1];
                        let _ = stream.read_exact(&mut len);
                        let mut name = vec![0u8; len[0] as usize];
                        let _ = stream.read_exact(&mut name);
                        String::from_utf8_lossy(&name).into_owned()
                    }
                    _ => String::new(),
                };
                let mut port_bytes = [0u8; 2];
                let _ = stream.read_exact(&mut port_bytes);
                let target_port = u16::from_be_bytes(port_bytes);
                *target.lock().unwrap() = Some((atyp, host.clone(), target_port));
                match mode {
                    SocksMode::RepFail => {
                        let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
                        return;
                    }
                    SocksMode::BadAtyp => {
                        let _ = stream.write_all(&[5, 0, 0, 9]);
                        return;
                    }
                    _ => {}
                }
                // 连真实目标并双向转发；域名目标按 127.0.0.1 处理（测试用）
                let connect_host = if atyp == 3 { "127.0.0.1".to_string() } else { host };
                let Ok(mut upstream) = std::net::TcpStream::connect((connect_host.as_str(), target_port)) else {
                    let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
                    return;
                };
                let _ = stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
                let mut a = stream.try_clone().unwrap();
                let mut b = upstream.try_clone().unwrap();
                let t = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut a, &mut b);
                    let _ = b.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut upstream, &mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = t.join();
            });
        }
    });
    (port, target)
}

#[derive(Clone, Copy, PartialEq)]
enum HttpProxyMode {
    Ok,
    Fail,
}

fn spawn_http_proxy(mode: HttpProxyMode) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") && buf.len() < 8192 {
                    match stream.read(&mut byte) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => buf.push(byte[0]),
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                if mode == HttpProxyMode::Fail {
                    let _ = stream.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
                    return;
                }
                let target = text
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                let Ok(mut upstream) = std::net::TcpStream::connect(&target) else {
                    let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
                    return;
                };
                let _ = stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                let mut a = stream.try_clone().unwrap();
                let mut b = upstream.try_clone().unwrap();
                let t = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut a, &mut b);
                    let _ = b.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut upstream, &mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = t.join();
            });
        }
    });
    port
}

fn echo_server() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                if let Ok(n) = stream.read(&mut buf) {
                    let _ = stream.write_all(&buf[..n]);
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn cov_proxy_dial() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let echo = echo_server();
    let timeout = Duration::from_secs(3);
    // socks5 无认证 + IPv4 目标
    let (port, target) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    let mut stream = dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 1);
    // 域名目标
    let mut stream = dial_via_proxy(&proxy, "localhost", echo, timeout).await.unwrap();
    stream.write_all(b"pong").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 3);
    // IPv6 目标（连不上也应先发 atyp=4；echo 只听 v4，预期失败但记录 atyp）
    let _ = dial_via_proxy(&proxy, "::1", echo, timeout).await;
    assert_eq!(target.lock().unwrap().clone().unwrap().0, 4);
    // 认证成功/失败/拒绝/REP 失败/坏 atyp
    let (port, _) = spawn_socks5_proxy(SocksMode::Auth);
    let proxy = DockerProxy {
        kind: "socks5".into(),
        host: "127.0.0.1".into(),
        port,
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_ok());
    let (port, _) = spawn_socks5_proxy(SocksMode::AuthFail);
    let proxy = DockerProxy { port, ..proxy.clone() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    for mode in [SocksMode::Reject, SocksMode::RepFail, SocksMode::BadAtyp] {
        let (port, _) = spawn_socks5_proxy(mode);
        let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
        assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    }
    // 握手超时
    let (port, _) = spawn_socks5_proxy(SocksMode::Silent);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, Duration::from_millis(300)).await.is_err());
    // 代理不可达 / 未知类型
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port: 1, ..Default::default() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    let (port, _) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "weird".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    assert!(matches!(
        dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await,
        Err(DockerError::InvalidParams(_))
    ));
    // http CONNECT 成功（带认证）/失败
    let port = spawn_http_proxy(HttpProxyMode::Ok);
    let proxy = DockerProxy {
        kind: "http".into(),
        host: "127.0.0.1".into(),
        port,
        username: Some("u".into()),
        password: Some("p".into()),
        ..Default::default()
    };
    let mut stream = dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    let port = spawn_http_proxy(HttpProxyMode::Fail);
    let proxy = DockerProxy { port, ..proxy.clone() };
    assert!(dial_via_proxy(&proxy, "127.0.0.1", echo, timeout).await.is_err());
    // start_proxy_forward
    let (port, _) = spawn_socks5_proxy(SocksMode::NoAuth);
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port, ..Default::default() };
    let (local, handle) = start_proxy_forward(proxy, "127.0.0.1".into(), echo, timeout).await.unwrap();
    let mut stream = tokio::net::TcpStream::connect(local).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
    handle.abort();
    let proxy = DockerProxy { kind: "socks5".into(), host: "127.0.0.1".into(), port: 1, ..Default::default() };
    assert!(start_proxy_forward(proxy, "127.0.0.1".into(), echo, timeout).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn cov_compose_cli() {
    // 与 tests::run_compose_without_docker_cli_is_err 共用 PATH_ENV_LOCK
    // 串行化进程级 PATH 修改，避免并行互相污染。
    let _guard = PATH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmp_dir("compose-cli");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let script = r#"#!/bin/sh
# 假 docker CLI：按参数模拟 compose 与资源清单
args="$*"
case "$args" in
  *"ps -aq"*)
    [ -f "$FAKE_STATE/containers" ] && cat "$FAKE_STATE/containers"
    exit 0;;
  *"network ls"*)
    [ -f "$FAKE_STATE/networks" ] && cat "$FAKE_STATE/networks"
    exit 0;;
  *"volume ls"*)
    [ -f "$FAKE_STATE/volumes" ] && cat "$FAKE_STATE/volumes"
    exit 0;;
  *"rm -f"*|*"network rm"*|*"volume rm"*)
    echo removed
    exit 0;;
esac
if [ -n "$FAKE_FAIL" ]; then
  echo "compose failed" >&2
  exit 3
fi
case "$args" in
  *"config --services"*)
    printf "web\ndb\n"
    ;;
  *" up"*)
    echo "newcontainer" > "$FAKE_STATE/containers"
    echo "newnetwork" > "$FAKE_STATE/networks"
    echo "newvolume" > "$FAKE_STATE/volumes"
    echo "started"
    if [ -n "$FAKE_SLEEP" ]; then sleep 10; fi
    ;;
  *" down"*) echo "stopped";;
  *" ps"*) echo "web running";;
  *" logs"*) echo "log line";;
  *) echo "ok $args";;
esac
exit 0
"#;
    let docker_bin = bin.join("docker");
    std::fs::write(&docker_bin, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&docker_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let compose_file = dir.join("docker-compose.yml");
    std::fs::write(&compose_file, "services:\n  web:\n    image: nginx\n").unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{}", bin.display(), old_path));
    let mut env = std::collections::HashMap::new();
    env.insert("FAKE_STATE".to_string(), state.to_string_lossy().into_owned());
    let params = ComposeParams {
        compose_file: compose_file.to_string_lossy().into_owned(),
        env: env.clone(),
        ..Default::default()
    };
    let result = async {
        let services = compose_validate(&params).await.unwrap();
        assert_eq!(services, vec!["web", "db"]);
        let out = compose_up(&params).await.unwrap();
        assert!(out.stdout.contains("started"));
        assert_eq!(out.exit_code, Some(0));
        let out = compose_down(&params).await.unwrap();
        assert!(out.stdout.contains("stopped"));
        // 流式回调
        let lines = StdArc::new(StdMutex::new(Vec::new()));
        let lines2 = lines.clone();
        let out = run_compose_streaming(
            &params,
            ComposeAction::Ps,
            None,
            Some(StdArc::new(move |kind, line| lines2.lock().unwrap().push((kind, line)))),
        )
        .await
        .unwrap();
        assert!(out.stdout.contains("web running"));
        assert!(!lines.lock().unwrap().is_empty());
        // 失败透传
        let mut fail_params = params.clone();
        fail_params.env.insert("FAKE_FAIL".into(), "1".into());
        let err = run_compose(&fail_params, ComposeAction::Up).await.unwrap_err();
        assert!(matches!(err, DockerError::Compose { code: Some(3), .. }), "{err}");
        // 取消 + 回滚新建资源
        let _ = std::fs::remove_file(state.join("containers"));
        let _ = std::fs::remove_file(state.join("networks"));
        let _ = std::fs::remove_file(state.join("volumes"));
        let mut sleep_params = params.clone();
        sleep_params.env.insert("FAKE_SLEEP".into(), "1".into());
        let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            cancel2.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let err = run_compose_cancellable(&sleep_params, ComposeAction::Up, Some(cancel))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("已取消"), "{err}");
        assert!(err.to_string().contains("已删除"), "{err}");
        // 取消但不回滚
        let mut no_rollback = sleep_params.clone();
        no_rollback.rollback_on_cancel = false;
        let cancel = StdArc::new(std::sync::atomic::AtomicBool::new(true));
        let err = run_compose_cancellable(&no_rollback, ComposeAction::Up, Some(cancel))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("未启用回滚"), "{err}");
    }
    .await;
    std::env::set_var("PATH", old_path);
    result
}
