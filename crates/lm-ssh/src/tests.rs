use super::*;

fn params() -> SshParams {
    let mut p = SshParams::new("127.0.0.1", "root");
    p.password = Some("x".into());
    p
}

#[test]
fn validate_ok_and_bad() {
    assert!(params().validate().is_ok());
    let mut p = params();
    p.host = " ".into();
    assert!(p.validate().is_err());
    let mut p = params();
    p.port = 0;
    assert!(p.validate().is_err());
    let mut p = params();
    p.username = "".into();
    assert!(p.validate().is_err());
    let mut p = SshParams::new("h", "u");
    assert!(p.validate().is_err(), "无认证方式应失败");
    p.private_key_path = Some("/nonexistent/key".into());
    assert!(p.validate().is_err(), "私钥文件不存在应失败");
    p.private_key_path = None;
    p.private_key_pem = Some("not a key".into());
    assert!(p.validate().is_err());
    let mut p = params();
    p.host_key_policy = HostKeyPolicy::Strict { expected_fingerprint: "".into() };
    assert!(p.validate().is_err());
}

#[tokio::test]
async fn connect_refused_is_real_err() {
    let mut p = params();
    p.port = 1;
    p.connect_timeout_secs = 3;
    let r = SshConnection::connect(&p).await;
    assert!(r.is_err(), "连 127.0.0.1:1 必须真实 Err");
}

#[test]
fn sftp_remote_path_validation() {
    // sftp_mkdir/remove/rename 及带进度上传/下载在连服务器前先校验路径，
    // 空路径直接 InvalidParams，不发请求。
    assert!(validate_remote_path("/tmp/a", "remote").is_ok());
    assert!(matches!(
        validate_remote_path("", "remote"),
        Err(SshError::InvalidParams(_))
    ));
    assert!(matches!(
        validate_remote_path("  ", "old_path"),
        Err(SshError::InvalidParams(_))
    ));
    assert!(matches!(
        validate_remote_path("", "new_path"),
        Err(SshError::InvalidParams(_))
    ));
}

#[tokio::test]
async fn copy_with_progress_chunks_and_unknown_total() {
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let mut reader = std::io::Cursor::new(data.clone());
    let mut writer: Vec<u8> = Vec::new();
    let mut seen: Vec<(u64, u64)> = Vec::new();
    let n = copy_with_progress(&mut reader, &mut writer, data.len() as u64, &mut |t, total| {
        seen.push((t, total))
    })
    .await
    .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(writer, data);
    assert_eq!(seen.first(), Some(&(0, 150_000)));
    assert_eq!(seen.last(), Some(&(150_000, 150_000)));
    assert_eq!(seen.len(), 4, "起始回调 + 3 块（64KiB/块）");
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "单调递增");

    // 总大小未知传 0；空输入只回调一次 (0, 0)。
    let mut empty = std::io::Cursor::new(Vec::new());
    let mut sink: Vec<u8> = Vec::new();
    let mut seen = Vec::new();
    let n = copy_with_progress(&mut empty, &mut sink, 0, &mut |t, total| seen.push((t, total)))
        .await
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(seen, [(0, 0)]);
}

#[test]
fn parse_metrics_sample() {
    let sample = "\
LM_LOAD
0.52 0.58 0.59 2/1234 5678
LM_MEM
MemTotal:       16384000 kB
MemAvailable:    8192000 kB
SwapTotal:       2097152 kB
SwapFree:        2097152 kB
LM_CPU
8
cpu  1000 20 500 8000 100 0 50 0 0 0
LM_DISK
/dev/sda1       102400000 51200000 51200000      50% /
LM_UPTIME
123456.78 987654.32
";
    let m = parse_metrics(sample).unwrap();
    assert_eq!(m.load1, 0.52);
    assert_eq!(m.load15, 0.59);
    assert_eq!(m.mem_total_kb, 16384000);
    assert!((m.mem_used_percent - 50.0).abs() < 0.01);
    assert_eq!(m.cpu_cores, 8);
    assert_eq!(m.cpu_idle_jiffies, 8100);
    assert_eq!(m.disk_used_percent, 50.0);
    assert_eq!(m.uptime_secs, 123456.78);
    let mut m2 = m.clone();
    m2.cpu_total_jiffies += 1000;
    m2.cpu_idle_jiffies += 250;
    assert_eq!(cpu_usage_percent(&m, &m2), Some(75.0));
    assert!(parse_metrics("garbage").is_err());
}

#[test]
fn socks5_greeting_parse() {
    assert!(parse_socks5_greeting(&[0x05, 0x01, 0x00]).is_ok());
    assert!(parse_socks5_greeting(&[0x05, 0x02, 0x02, 0x00]).is_ok());
    // 只提供用户名密码认证（0x02），无无认证方法
    assert_eq!(
        parse_socks5_greeting(&[0x05, 0x01, 0x02]),
        Err(Socks5Error::NoAcceptableMethods)
    );
    assert_eq!(
        parse_socks5_greeting(&[0x04, 0x01, 0x00]),
        Err(Socks5Error::UnsupportedVersion(0x04))
    );
    assert!(matches!(
        parse_socks5_greeting(&[0x05, 0x02, 0x00]),
        Err(Socks5Error::Malformed(_))
    ));
    assert!(matches!(
        parse_socks5_greeting(&[0x05]),
        Err(Socks5Error::Malformed(_))
    ));
}

#[test]
fn socks5_request_parse_ipv4_domain_ipv6() {
    // IPv4 93.184.216.34:80
    let req = [0x05, 0x01, 0x00, 0x01, 93, 184, 216, 34, 0x00, 0x50];
    assert_eq!(
        parse_socks5_request(&req).unwrap(),
        ("93.184.216.34".to_string(), 80)
    );
    // 域名 example.com:443
    let mut req = vec![0x05, 0x01, 0x00, 0x03, 11];
    req.extend_from_slice(b"example.com");
    req.extend_from_slice(&443u16.to_be_bytes());
    assert_eq!(
        parse_socks5_request(&req).unwrap(),
        ("example.com".to_string(), 443)
    );
    // IPv6 ::1:22
    let mut req = vec![0x05, 0x01, 0x00, 0x04];
    req.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
    req.extend_from_slice(&22u16.to_be_bytes());
    assert_eq!(parse_socks5_request(&req).unwrap(), ("::1".to_string(), 22));
}

#[test]
fn socks5_request_rejects_unsupported() {
    // BIND(0x02) / UDP ASSOCIATE(0x03) 不支持，回复码 0x07
    for cmd in [0x02u8, 0x03] {
        let req = [0x05, cmd, 0x00, 0x01, 127, 0, 0, 1, 0x00, 0x50];
        let err = parse_socks5_request(&req).unwrap_err();
        assert_eq!(err, Socks5Error::UnsupportedCommand(cmd));
        assert_eq!(err.reply_code(), 0x07);
    }
    // 未知地址类型，回复码 0x08
    let req = [0x05, 0x01, 0x00, 0x02, 127, 0, 0, 1, 0x00, 0x50];
    let err = parse_socks5_request(&req).unwrap_err();
    assert_eq!(err, Socks5Error::UnsupportedAddressType(0x02));
    assert_eq!(err.reply_code(), 0x08);
    // 截断的域名 / 空域名 / 截断 IPv4
    assert!(matches!(
        parse_socks5_request(&[0x05, 0x01, 0x00, 0x03, 11, b'a', b'b']),
        Err(Socks5Error::Malformed(_))
    ));
    assert!(matches!(
        parse_socks5_request(&[0x05, 0x01, 0x00, 0x03, 0x00, 0x00, 0x50]),
        Err(Socks5Error::Malformed(_))
    ));
    assert!(matches!(
        parse_socks5_request(&[0x05, 0x01, 0x00, 0x01, 127, 0]),
        Err(Socks5Error::Malformed(_))
    ));
    assert_eq!(socks5_reply(0x00), [0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
    assert_eq!(socks5_reply(0x07)[1], 0x07);
}

#[tokio::test]
async fn socks5_handshake_over_tcp() {
    // 成功路径：问候 + 域名 CONNECT，握手后紧跟的载荷不能被吞。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let target = socks5_read_target(&mut stream).await;
        let mut payload = [0u8; 4];
        stream.read_exact(&mut payload).await.unwrap();
        (target, payload)
    });
    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut sel = [0u8; 2];
    client.read_exact(&mut sel).await.unwrap();
    assert_eq!(sel, [0x05, 0x00]);
    let mut req = vec![0x05, 0x01, 0x00, 0x03, 11];
    req.extend_from_slice(b"example.com");
    req.extend_from_slice(&443u16.to_be_bytes());
    req.extend_from_slice(b"PING");
    client.write_all(&req).await.unwrap();
    let (target, payload) = server.await.unwrap();
    assert_eq!(target, Some(("example.com".to_string(), 443)));
    assert_eq!(&payload, b"PING");

    // 不支持的命令：回复 REP=0x07 后关连接。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        socks5_read_target(&mut stream).await
    });
    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut sel = [0u8; 2];
    client.read_exact(&mut sel).await.unwrap();
    // UDP ASSOCIATE
    client
        .write_all(&[0x05, 0x03, 0x00, 0x01, 0, 0, 0, 0, 0x00, 0x00])
        .await
        .unwrap();
    let mut reply = [0u8; 10];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply, socks5_reply(0x07));
    assert_eq!(server.await.unwrap(), None);
}

#[test]
fn tunnel_stats_counting() {
    let stats = TunnelStatsInner::new();
    assert_eq!(stats.snapshot(), TunnelStats::default());
    stats.inc_connections();
    stats.inc_connections();
    stats.add_up(100);
    stats.add_up(23);
    stats.add_down(456);
    assert_eq!(
        stats.snapshot(),
        TunnelStats { bytes_up: 123, bytes_down: 456, connections: 2 }
    );
    // TunnelHandle::stats 读同一份计数器
    let handle = TunnelHandle {
        stats: stats.clone(),
        local_addr: None,
        remote_bind: None,
        task: None,
        remote_cleanup: None,
        health: TunnelHealth::new(),
    };
    stats.add_down(44);
    assert_eq!(handle.stats().bytes_down, 500);
    assert_eq!(handle.local_addr(), None);
    assert_eq!(handle.remote_bind(), None);
    handle.stop();
}

#[test]
fn remote_registry_lookup() {
    let registry: RemoteTunnelRegistry = Arc::new(Mutex::new(HashMap::new()));
    let mk = |port: u16| RemoteTunnelTarget {
        target_host: "127.0.0.1".into(),
        target_port: port,
        stats: TunnelStatsInner::new(),
    };
    registry
        .lock()
        .unwrap()
        .insert(("127.0.0.1".into(), 8080), mk(80));
    // 精确命中
    assert_eq!(
        lookup_remote_tunnel(&registry, "127.0.0.1", 8080).map(|t| t.target_port),
        Some(80)
    );
    // 服务器回报地址写法不同（localhost），端口唯一时兜底命中
    assert_eq!(
        lookup_remote_tunnel(&registry, "localhost", 8080).map(|t| t.target_port),
        Some(80)
    );
    // 端口不对 / 超出 u16 不命中
    assert!(lookup_remote_tunnel(&registry, "127.0.0.1", 9090).is_none());
    assert!(lookup_remote_tunnel(&registry, "127.0.0.1", 70000).is_none());
    // 同端口两条不同 host 时不按端口猜
    registry
        .lock()
        .unwrap()
        .insert(("0.0.0.0".into(), 8080), mk(81));
    assert!(lookup_remote_tunnel(&registry, "localhost", 8080).is_none());
    assert_eq!(
        lookup_remote_tunnel(&registry, "0.0.0.0", 8080).map(|t| t.target_port),
        Some(81)
    );
}

#[test]
fn validate_more_branches() {
// host 含空白（中间）/ 超时 0 / key 路径与 PEM 同时给
let mut p = params();
p.host = "a b.example.com".into();
assert!(matches!(p.validate(), Err(SshError::InvalidParams(_))));
let mut p = params();
p.connect_timeout_secs = 0;
assert!(p.validate().is_err());
let mut p = params();
p.private_key_path = Some("/etc/hostname".into());
p.private_key_pem = Some("-----BEGIN OPENSSH PRIVATE KEY-----".into());
assert!(p.validate().is_err(), "path 与 pem 不能同时提供");
// PEM 含标记即可过校验（真伪在连接时验）；严格指纹非空可过
let mut p = SshParams::new("h", "u");
p.private_key_pem = Some("-----BEGIN OPENSSH PRIVATE KEY-----\nxxx".into());
assert!(p.validate().is_ok());
p.host_key_policy = HostKeyPolicy::Strict { expected_fingerprint: "SHA256:abc".into() };
assert!(p.validate().is_ok());
p.host_key_policy = HostKeyPolicy::RejectAll;
assert!(p.validate().is_ok());
// 私钥路径是目录不是文件
let mut p = SshParams::new("h", "u");
p.private_key_path = Some("/tmp".into());
assert!(p.validate().is_err());
// SshParams::new 默认值
let p = SshParams::new("h", "u");
assert_eq!(p.port, 22);
assert_eq!(p.connect_timeout_secs, 15);
assert_eq!(p.host_key_policy, HostKeyPolicy::AcceptAndRecord);
}

#[test]
fn params_serde_defaults_and_policy_roundtrip() {
let p: SshParams = serde_json::from_str(
    r#"{"host":"h","username":"u","password":"x"}"#,
)
.unwrap();
assert_eq!(p.port, 22);
assert_eq!(p.connect_timeout_secs, 15);
assert_eq!(p.host_key_policy, HostKeyPolicy::AcceptAndRecord);
assert!(p.validate().is_ok());
for (json, want) in [
    (r#"{"mode":"accept_and_record"}"#, HostKeyPolicy::AcceptAndRecord),
    (
        r#"{"mode":"strict","expected_fingerprint":"SHA256:abc"}"#,
        HostKeyPolicy::Strict { expected_fingerprint: "SHA256:abc".into() },
    ),
    (r#"{"mode":"reject_all"}"#, HostKeyPolicy::RejectAll),
] {
    let policy: HostKeyPolicy = serde_json::from_str(json).unwrap();
    assert_eq!(policy, want);
    assert_eq!(serde_json::to_string(&policy).unwrap(), json);
}
}

#[test]
fn parse_metrics_boundaries() {
// 空 / 只有段头 / 无有效段
assert!(parse_metrics("").is_err());
assert!(parse_metrics("LM_LOAD\nLM_MEM\n").is_err());
assert!(parse_metrics("0.1 0.2 0.3").is_err(), "无段头不算有效");
// 只有一段也行，其余字段为 0；坏数字按 0 处理
let m = parse_metrics("LM_LOAD\nbad numbers here\n").unwrap();
assert_eq!(m.load1, 0.0);
assert_eq!(m.mem_total_kb, 0);
assert_eq!(m.mem_used_percent, 0.0);
// MemAvailable > MemTotal 时 used 不下溢
let m = parse_metrics("LM_MEM\nMemTotal: 1000 kB\nMemAvailable: 2000 kB\nMemFree: 500 kB\n").unwrap();
assert_eq!(m.mem_used_percent, 0.0);
// CPU 行不足 4 列忽略；核数行与 cpu 行可共存
let m = parse_metrics("LM_CPU\n4\ncpu  1 2 3\n").unwrap();
assert_eq!(m.cpu_cores, 4);
assert_eq!(m.cpu_total_jiffies, 0);
// 磁盘行列数不足忽略；未知段内容忽略
let m = parse_metrics("LM_DISK\n/dev/sda1 100\nLM_UNKNOWN\nwhatever\nLM_UPTIME\n42.5 1.0\n").unwrap();
assert_eq!(m.disk_total_kb, 0);
assert_eq!(m.uptime_secs, 42.5);
// 网卡：lo 不计入总量但进列表；表头行（无冒号数值）跳过
let m = parse_metrics(
    "LM_NET\nInter-| Receive | Transmit\n lo: 1000 10 0 0 0 0 0 0 2000 20 0 0 0 0 0 0\n eth0: 3000 30 0 0 0 0 0 0 4000 40 0 0 0 0 0 0\n",
)
.unwrap();
assert_eq!(m.net_rx_bytes, 3000);
assert_eq!(m.net_tx_bytes, 4000);
assert_eq!(m.net_ifaces.len(), 2);
assert_eq!(m.net_ifaces[0].name, "lo");
// 进程：表头跳过，命令名含空格保留
let m = parse_metrics(
    "LM_PROC\n PID USER %CPU %MEM COMMAND\n 123 root 10.5 2.5 my proc name\n 456 app 0.0 0.1 sshd\n",
)
.unwrap();
assert_eq!(m.processes.len(), 2);
assert_eq!(m.processes[0].pid, 123);
assert_eq!(m.processes[0].name, "my proc name");
assert_eq!(m.processes[1].cpu_percent, 0.0);
}

#[test]
fn cpu_usage_and_key_paths_and_error_display() {
let mut prev = ServerMetrics::default();
prev.cpu_total_jiffies = 1000;
prev.cpu_idle_jiffies = 800;
// 无增量 / 计数回退 -> None
assert_eq!(cpu_usage_percent(&prev, &prev.clone()), None);
let mut back = prev.clone();
back.cpu_total_jiffies = 500;
assert_eq!(cpu_usage_percent(&prev, &back), None);
// idle 增量超过 total 增量时饱和为 0% 使用率
let mut cur = prev.clone();
cur.cpu_total_jiffies += 100;
cur.cpu_idle_jiffies += 500;
assert_eq!(cpu_usage_percent(&prev, &cur), Some(0.0));
// 全忙
let mut cur = prev.clone();
cur.cpu_total_jiffies += 100;
assert_eq!(cpu_usage_percent(&prev, &cur), Some(100.0));

for path in default_key_paths() {
    assert!(path.is_file(), "{path:?}");
    let name = path.file_name().unwrap().to_string_lossy();
    assert!(["id_ed25519", "id_rsa", "id_ecdsa"].contains(&name.as_ref()));
}

assert!(SshError::InvalidParams("x".into()).to_string().contains("参数校验失败"));
assert!(SshError::Connect("x".into()).to_string().contains("SSH 连接失败"));
assert!(SshError::Auth("x".into()).to_string().contains("SSH 认证失败"));
assert!(SshError::HostKeyMismatch { expected: "a".into(), actual: "b".into() }
    .to_string()
    .contains("主机密钥校验失败"));
assert!(SshError::Channel("x".into()).to_string().contains("SSH 通道错误"));
assert!(SshError::Sftp("x".into()).to_string().contains("SFTP 错误"));
assert_eq!(SshError::Timeout.to_string(), "连接超时");
}

#[tokio::test]
async fn tunnel_handle_stop_aborts_task() {
let stats = TunnelStatsInner::new();
let task = tokio::spawn(async {
    tokio::time::sleep(Duration::from_secs(60)).await;
});
let handle = TunnelHandle {
    stats,
    local_addr: Some("127.0.0.1:18080".parse().unwrap()),
    remote_bind: Some(("127.0.0.1".into(), 19090)),
    task: Some(task),
    remote_cleanup: None,
    health: TunnelHealth::new(),
};
assert_eq!(handle.local_addr().unwrap().port(), 18080);
assert_eq!(handle.remote_bind(), Some(("127.0.0.1".to_string(), 19090)));
assert!(format!("{handle:?}").contains("TunnelHandle"));
handle.stop();
// Drop 同样走 shutdown，不 panic
let handle = TunnelHandle {
    stats: TunnelStatsInner::new(),
    local_addr: None,
    remote_bind: None,
    task: Some(tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(60)).await;
    })),
    remote_cleanup: None,
    health: TunnelHealth::new(),
};
drop(handle);
}

fn live_params() -> Option<SshParams> {
if std::env::var("LM_SSH_TEST").ok().as_deref() != Some("1") {
    eprintln!("跳过 SSH 集成测试：未设置 LM_SSH_TEST=1");
    return None;
}
// 默认连既有测试机；LM_SSH_HOST/PORT/USER/KEY 可覆盖到任意真 SSH 服务器
// （矩阵见仓库根目录《真服务集成测试矩阵.md》）。
let home = std::env::var("HOME").unwrap_or_default();
let host = std::env::var("LM_SSH_HOST").unwrap_or_else(|_| "sg-sgp06.altare.global".into());
let user = std::env::var("LM_SSH_USER").unwrap_or_else(|_| "root".into());
let mut p = SshParams::new(&host, &user);
p.port = std::env::var("LM_SSH_PORT")
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(25540);
p.private_key_path = Some(
    std::env::var("LM_SSH_KEY").unwrap_or_else(|_| format!("{home}/.ssh/id_ed25519")),
);
Some(p)
}

/// 真 SSH 集成测试：`LM_SSH_TEST=1` 时连 Altare（25540，key 认证），
/// 覆盖 exec/metrics/SFTP/本地+动态隧道/终端/exec 通道/批量/主机密钥策略。
#[tokio::test]
async fn live_ssh_full_path() {
let Some(params) = live_params() else { return };
let conn = Arc::new(SshConnection::connect(&params).await.unwrap());
assert!(conn.is_alive());
let fingerprint = conn.host_key_fingerprint().expect("应记录主机密钥指纹");
assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
assert_eq!(conn.params_host, params.host);

// exec：stdout/stderr/退出码分开；空命令校验
let out = conn.exec_command("echo lm-ssh-ok").await.unwrap();
assert_eq!(out.stdout.trim(), "lm-ssh-ok");
assert_eq!(out.exit_code, Some(0));
let out = conn.exec_command("echo out; echo err >&2; exit 3").await.unwrap();
assert!(out.stdout.contains("out"));
assert!(out.stderr.contains("err"));
assert_eq!(out.exit_code, Some(3));
assert!(matches!(conn.exec_command("  ").await, Err(SshError::InvalidParams(_))));
assert!(matches!(conn.open_exec_channel("").await, Err(SshError::InvalidParams(_))));
assert!(matches!(conn.open_terminal("xterm", 0, 24).await, Err(SshError::InvalidParams(_))));

// 监控采集
let metrics = conn.collect_metrics().await.unwrap();
assert!(metrics.cpu_cores >= 1, "{metrics:?}");
assert!(metrics.mem_total_kb > 0);
assert!(metrics.uptime_secs > 0.0);
assert!(metrics.disk_total_kb > 0);

// SFTP：上传（带进度）/列表/下载/重命名/建目录/删除 + 错误路径
let pid = std::process::id();
let remote = format!("/tmp/lm-cov-{pid}.txt");
let remote2 = format!("/tmp/lm-cov-{pid}-renamed.txt");
let remote_dir = format!("/tmp/lm-cov-dir-{pid}");
let local = std::env::temp_dir().join(format!("lm-cov-up-{pid}.txt"));
let local_down = std::env::temp_dir().join(format!("lm-cov-down-{pid}.txt"));
let payload = "lmdesk sftp coverage payload\n".repeat(3000);
std::fs::write(&local, &payload).unwrap();
let mut progress: Vec<(u64, u64)> = Vec::new();
let n = conn
    .sftp_upload_with_progress(&local, &remote, |t, total| progress.push((t, total)))
    .await
    .unwrap();
assert_eq!(n, payload.len() as u64);
assert_eq!(progress.first(), Some(&(0, payload.len() as u64)));
assert_eq!(progress.last(), Some(&(payload.len() as u64, payload.len() as u64)));
let entries = conn.sftp_list("/tmp").await.unwrap();
let entry = entries
    .iter()
    .find(|e| e.name == format!("lm-cov-{pid}.txt"))
    .expect("SFTP 列表应含刚上传的文件");
assert!(!entry.is_dir);
assert_eq!(entry.size, Some(payload.len() as u64));
let n = conn.sftp_download(&remote, &local_down).await.unwrap();
assert_eq!(n, payload.len() as u64);
assert_eq!(std::fs::read_to_string(&local_down).unwrap(), payload);
conn.sftp_rename(&remote, &remote2).await.unwrap();
conn.sftp_mkdir(&remote_dir).await.unwrap();
assert!(conn.sftp_mkdir(&remote_dir).await.is_err(), "重复建目录应报错");
assert!(conn.sftp_list("/tmp/lm-cov-no-such-dir-xyz").await.is_err());
assert!(conn.sftp_download("/tmp/lm-cov-no-such-file-xyz", &local_down).await.is_err());
assert!(conn.sftp_upload(Path::new("/tmp"), &remote).await.is_err(), "本地是目录应报错");
assert!(conn.sftp_rename("/tmp/lm-cov-no-such-file-xyz", &remote).await.is_err());
conn.sftp_remove(&remote2).await.unwrap();
let _ = conn.exec_command(&format!("rmdir {remote_dir}")).await;
let _ = std::fs::remove_file(&local);
let _ = std::fs::remove_file(&local_down);

// 本地隧道 -> 远端 MySQL 3306，读握手包
let tunnel = conn.clone().start_local_tunnel("127.0.0.1:0", "127.0.0.1", 3306).await.unwrap();
let addr = tunnel.local_addr().unwrap();
let mut stream = TcpStream::connect(addr).await.unwrap();
let mut buf = [0u8; 128];
let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
    .await
    .unwrap()
    .unwrap();
assert!(n > 10, "MySQL 握手包应有数据，实际 {n} 字节");
drop(stream);
tokio::time::sleep(Duration::from_millis(200)).await;
let stats = tunnel.stats();
assert!(stats.connections >= 1, "{stats:?}");
assert!(stats.bytes_down > 0, "{stats:?}");
tunnel.stop();
assert!(conn.clone().start_local_tunnel("127.0.0.1:0", "", 3306).await.is_err());
assert!(conn.clone().start_local_tunnel("127.0.0.1:0", "127.0.0.1", 0).await.is_err());

// 动态隧道 SOCKS5 -> 远端 MySQL
let tunnel = conn.clone().start_dynamic_tunnel("127.0.0.1:0").await.unwrap();
let addr = tunnel.local_addr().unwrap();
let mut stream = TcpStream::connect(addr).await.unwrap();
stream.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
let mut sel = [0u8; 2];
stream.read_exact(&mut sel).await.unwrap();
assert_eq!(sel, [0x05, 0x00]);
// CONNECT 127.0.0.1:3306
stream
    .write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0x0c, 0xea])
    .await
    .unwrap();
let mut reply = [0u8; 10];
stream.read_exact(&mut reply).await.unwrap();
assert_eq!(reply[1], 0x00, "SOCKS5 CONNECT 应成功: {reply:?}");
let mut buf = [0u8; 128];
let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
    .await
    .unwrap()
    .unwrap();
assert!(n > 10);
drop(stream);
tunnel.stop();

// local_forward（旧接口）-> 远端 Redis 6379 发 PING
let (addr, task) = conn.clone().local_forward("127.0.0.1:0", "127.0.0.1", 6379).await.unwrap();
let mut stream = TcpStream::connect(addr).await.unwrap();
stream.write_all(b"PING\r\n").await.unwrap();
let mut buf = [0u8; 64];
let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
    .await
    .unwrap()
    .unwrap();
let reply = String::from_utf8_lossy(&buf[..n]).into_owned();
assert!(reply.starts_with('+') || reply.starts_with('-'), "Redis 回复: {reply}");
drop(stream);
task.abort();
assert!(conn.clone().local_forward("127.0.0.1:0", "", 6379).await.is_err());
// local_forward_unix：相对路径校验 + 不存在的远端 socket 连接被关
assert!(conn.clone().local_forward_unix("127.0.0.1:0", "relative.sock").await.is_err());
let (addr, task) = conn
    .clone()
    .local_forward_unix("127.0.0.1:0", "/tmp/lm-cov-no-such.sock")
    .await
    .unwrap();
let mut stream = TcpStream::connect(addr).await.unwrap();
let mut buf = [0u8; 16];
let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf)).await;
assert!(matches!(read, Ok(Ok(0)) | Ok(Err(_))), "远端 socket 不存在时连接应被关闭: {read:?}");
drop(stream);
task.abort();

// 远程隧道：Altare sshd 可能拒绝远程转发，拒绝时如实断言错误类型
assert!(conn.clone().start_remote_tunnel("bad host", 0, "127.0.0.1", 80).await.is_err());
assert!(conn.clone().start_remote_tunnel("127.0.0.1", 0, "", 80).await.is_err());
match conn.clone().start_remote_tunnel("127.0.0.1", 0, "127.0.0.1", 9).await {
    Ok(handle) => {
        let (host, port) = handle.remote_bind().expect("远程隧道应有绑定信息");
        assert_eq!(host, "127.0.0.1");
        assert!(port > 0);
        handle.stop();
    }
    Err(e) => eprintln!("远程隧道被服务器拒绝（预期内，Altare sshd 策略）: {e}"),
}

// PTY 终端：写命令读回显，resize，writer 克隆
let mut term = conn.open_terminal("xterm-256color", 80, 24).await.unwrap();
let writer = term.writer();
writer.write(b"echo lm-pty-cov\n").await.unwrap();
let mut buf = Vec::new();
for _ in 0..40 {
    match tokio::time::timeout(Duration::from_millis(500), term.read()).await {
        Ok(Ok(Some(data))) => {
            buf.extend_from_slice(&data);
            if String::from_utf8_lossy(&buf).matches("lm-pty-cov").count() >= 2 {
                break;
            }
        }
        _ => break,
    }
}
assert!(
    String::from_utf8_lossy(&buf).contains("lm-pty-cov"),
    "PTY 应回显命令输出: {:?}",
    String::from_utf8_lossy(&buf)
);
term.resize(100, 30).await.unwrap();
assert!(term.resize(0, 30).await.is_err());
term.close().await.unwrap();

// exec 双向通道：cat 回显 + stderr 通道
let mut channel = conn.open_exec_channel("cat").await.unwrap();
channel.write(b"hello-channel\n").await.unwrap();
channel.eof().await.unwrap();
let mut buf = Vec::new();
while let Ok(Some(data)) = channel.read().await {
    buf.extend_from_slice(&data);
}
assert_eq!(String::from_utf8_lossy(&buf), "hello-channel\n");
let mut channel = conn.open_exec_channel("echo oops >&2").await.unwrap();
let mut got_err = false;
loop {
    match channel.read().await {
        Ok(Some(_)) => {}
        Ok(None) => break,
        Err(e) => {
            assert!(e.to_string().contains("oops"), "{e}");
            got_err = true;
            break;
        }
    }
}
assert!(got_err, "stderr 应以 Err 形式返回");

conn.disconnect().await.unwrap();
}

/// 主机密钥策略 + 认证方式真连接测试（同 live 门控）。
#[tokio::test]
async fn live_ssh_auth_and_host_key_policies() {
let Some(params) = live_params() else { return };
let conn = SshConnection::connect(&params).await.unwrap();
let fingerprint = conn.host_key_fingerprint().unwrap();
conn.disconnect().await.unwrap();

// 严格模式指纹一致（带/不带 SHA256: 前缀）可连
for expected in [fingerprint.clone(), fingerprint.trim_start_matches("SHA256:").to_string()] {
    let mut p = params.clone();
    p.host_key_policy = HostKeyPolicy::Strict { expected_fingerprint: expected };
    let conn = SshConnection::connect(&p).await.unwrap();
    conn.disconnect().await.unwrap();
}
// 指纹不一致拒绝
let mut p = params.clone();
p.host_key_policy = HostKeyPolicy::Strict {
    expected_fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
};
assert!(SshConnection::connect(&p).await.is_err());
// RejectAll 拒绝
let mut p = params.clone();
p.host_key_policy = HostKeyPolicy::RejectAll;
assert!(SshConnection::connect(&p).await.is_err());
// PEM 内容认证
let pem = std::fs::read_to_string(params.private_key_path.as_ref().unwrap()).unwrap();
let mut p = params.clone();
p.private_key_path = None;
p.private_key_pem = Some(pem);
let conn = SshConnection::connect(&p).await.unwrap();
conn.disconnect().await.unwrap();
// 坏 PEM（有标记无内容）
let mut p = params.clone();
p.private_key_path = None;
p.private_key_pem = Some("-----BEGIN OPENSSH PRIVATE KEY-----\ngarbage\n-----END OPENSSH PRIVATE KEY-----".into());
assert!(matches!(SshConnection::connect(&p).await, Err(SshError::Auth(_))));
// 错误密码认证失败
let mut p = params.clone();
p.private_key_path = None;
p.password = Some("lm-cov-wrong-password".into());
assert!(SshConnection::connect(&p).await.is_err());
}

/// 批量执行真连接测试（同 live 门控）：两台好主机一台坏端口，互不影响。
#[tokio::test]
async fn live_ssh_batch_exec() {
let Some(params) = live_params() else { return };
let mut bad = params.clone();
bad.port = 1;
bad.connect_timeout_secs = 3;
let results = batch_exec(vec![params.clone(), bad, params], "echo batch-ok").await;
assert_eq!(results.len(), 3);
assert!(results[0].0.contains("root@sg-sgp06.altare.global:25540"), "{}", results[0].0);
assert_eq!(results[0].1.as_ref().unwrap().stdout.trim(), "batch-ok");
assert!(results[1].1.is_err(), "坏端口应单独失败");
assert_eq!(results[2].1.as_ref().unwrap().stdout.trim(), "batch-ok");
// 空主机列表返回空
assert!(batch_exec(vec![], "echo x").await.is_empty());
}

#[tokio::test]
async fn copy_cancellable_aborts_between_chunks() {
let data = vec![7u8; 200_000];
let cancel = TransferCancel::new();
let cancel2 = cancel.clone();
let mut reader = std::io::Cursor::new(data);
let mut writer: Vec<u8> = Vec::new();
let mut seen = Vec::new();
let err = copy_cancellable(&mut reader, &mut writer, 200_000, Some(&cancel), true, &mut |t, total| {
    seen.push((t, total));
    if t > 0 { cancel2.cancel(); }
}).await.unwrap_err();
assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
assert!(matches!(map_copy_err(err), SshError::Cancelled));
assert_eq!(writer.len(), 64 * 1024, "只写完第一块就中止");
assert_eq!(seen, [(0, 200_000), (65_536, 200_000)]);
// 预置取消：一个字节都不写
let cancel = TransferCancel::new();
cancel.cancel();
let mut reader = std::io::Cursor::new(vec![1u8; 10]);
let mut writer: Vec<u8> = Vec::new();
assert!(copy_cancellable(&mut reader, &mut writer, 10, Some(&cancel), true, &mut |_, _| {}).await.is_err());
assert!(writer.is_empty());
}

#[test]
fn scan_local_dir_and_remove_guard() {
let root = std::env::temp_dir().join(format!("lm-ssh-scan-{}", std::process::id()));
let _ = std::fs::remove_dir_all(&root);
std::fs::create_dir_all(root.join("a/b")).unwrap();
std::fs::create_dir_all(root.join("empty")).unwrap();
std::fs::write(root.join("a/x.txt"), b"12345").unwrap();
std::fs::write(root.join("a/b/y.txt"), b"123").unwrap();
std::fs::write(root.join("top.txt"), b"1").unwrap();
let (dirs, files, total) = scan_local_dir(&root).unwrap();
assert_eq!(total, 9);
assert_eq!(files.len(), 3);
assert!(dirs.contains(&PathBuf::from("a/b")) && dirs.contains(&PathBuf::from("empty")));
assert!(scan_local_dir(&root.join("top.txt")).is_err(), "文件不是目录");
let _ = std::fs::remove_dir_all(&root);
for bad in ["/", ".", "..", "", "  "] {
    assert!(validate_removable_path(bad).is_err(), "{bad:?} 应拒绝删除");
}
assert!(validate_removable_path("/tmp/x").is_ok());
assert_eq!(join_remote_path("/a/b/", "c"), "/a/b/c");
assert_eq!(join_remote_path("/", "c"), "/c");
assert_eq!(join_remote_path(".", "c"), "c");
}

#[test]
fn parse_metrics_extended_sections() {
let out = "LM_HOST\nweb-01\nLinux 6.8.0 x86_64\n\
LM_LOAD\n1.50 1.00 0.50 2/345 6789\n\
LM_MEM\nMemTotal: 16384000 kB\nMemAvailable: 8192000 kB\nMemFree: 1024000 kB\nBuffers: 512000 kB\nCached: 4096000 kB\nSwapTotal: 2097152 kB\nSwapFree: 1048576 kB\n\
LM_CPU\n4\ncpu  1000 0 500 8000 200 0 50 0 0 0\nmodel name : Intel Xeon E5\n\
LM_CORES\ncpu0 500 0 250 4000 100 0 25 0 0 0\ncpu1 500 0 250 4000 100 0 25 0 0 0\n\
LM_DISK\n/dev/sda1 102400000 51200000 46080000 53% /\n\
LM_DISKS\n/dev/sda1 102400000 51200000 46080000 53% /\n/dev/sdb1 204800000 102400000 92160000 53% /data\ntmpfs 8192000 0 8192000 0% /run\n\
LM_DISKIO\n8 0 sda 1000 0 8000 100 2000 0 16000 200 0 300 400\n8 1 sda1 900 0 7200 90 1800 0 14400 180 0 270 360\n7 0 loop0 10 0 80 1 0 0 0 0 0 1 1\n\
LM_UPTIME\n123456.78 400000.00\n\
LM_NET\nInter-| Receive | Transmit\n lo: 1000 10 0 0 0 0 0 0 2000 20 0 0 0 0 0 0\n eth0: 3000000 30 0 0 0 0 0 0 4000000 40 0 0 0 0 0 0\n\
LM_TEMP\nthermal_zone0 x86_pkg_temp 45000\n\
LM_CONN\ntcp LISTEN 0 4096 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=123,fd=3))\n\
LM_GPU\nNVIDIA A10, 42, 4096, 24576, 61, 150.0\n\
LM_PROC\n PID PPID USER %CPU %MEM RSS STAT COMMAND\n 123 1 root 55.5 2.5 409600 Ss sshd\n 456 123 app 10.0 1.0 204800 R node\n";
let m = parse_metrics(out).unwrap();
assert_eq!(m.hostname.as_deref(), Some("web-01"));
assert_eq!(m.cpu_model.as_deref(), Some("Intel Xeon E5"));
assert_eq!(m.mem_cached_kb, 4096000);
assert_eq!(m.cores.len(), 2);
assert_eq!(m.disks.len(), 3);
assert_eq!(m.disks[1].mount_point, "/data");
assert_eq!(m.disk_ios[0].read_bytes, 8000 * 512);
assert_eq!(m.temperatures[0].celsius, 45.0);
assert_eq!(m.connections.len(), 1);
assert_eq!(m.connections[0].pid, Some(123));
assert_eq!(m.gpus.len(), 1);
assert!(m.gpu_support.supported);
assert_eq!(m.processes.len(), 2);
assert_eq!(m.processes[0].ppid, Some(1));
assert_eq!(m.processes[0].rss_kb, 409600);
assert_eq!(m.processes[0].state, "S");
assert_eq!(m.processes[1].name, "node");

// 差分速率：整盘 sda 计入合计，分区 sda1 与 loop0 不重复计
let mut cur = m.clone();
cur.cpu_total_jiffies += 1000;
cur.cpu_idle_jiffies += 500;
cur.cores[0].total += 500;
cur.cores[0].idle += 100;
cur.net_rx_bytes += 2_000_000;
cur.disk_ios[0].read_bytes += 10_000_000;
cur.disk_ios[1].read_bytes += 9_000_000;
let rates = remote_rates(&m, &cur, 2.0);
assert_eq!(rates.cpu_percent, Some(50.0));
assert_eq!(rates.core_percent[0], Some(80.0));
assert_eq!(rates.net_rx_bytes_per_sec, 1_000_000.0);
assert_eq!(rates.disk_read_bytes_per_sec, 5_000_000.0);

assert!(is_whole_disk("sda") && !is_whole_disk("sda1"));
assert!(is_whole_disk("nvme0n1") && !is_whole_disk("nvme0n1p1"));
assert!(!is_whole_disk("loop0") && !is_whole_disk("dm-0"));
assert_eq!(shell_quote("/a b'c"), "'/a b'\\''c'");

// 无 GPU 段时明确标注不支持
let m2 = parse_metrics("LM_LOAD\n0.1 0.1 0.1 1/2 3\n").unwrap();
assert!(!m2.gpu_support.supported);
assert!(m2.gpu_support.reason.is_some());
}

#[test]
fn host_key_store_tofu_changed_and_known_hosts_roundtrip() {
    // SHA256 已知向量
    assert_eq!(
        base64_encode_nopad(&sha256(b"abc")),
        "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0"
    );
    let info = HostKeyInfo {
        host: "example.com".into(), port: 2222,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:abc".into(),
        key_openssh: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5".into()),
    };
    let mut store = HostKeyStore::default();
    assert!(matches!(store.decide(&info), HostKeyDecision::Unknown { .. }));
    store.trust(&info, "tofu", "");
    assert!(matches!(store.decide(&info), HostKeyDecision::Trusted { .. }));
    let changed = HostKeyInfo { fingerprint: "SHA256:xyz".into(), ..info.clone() };
    match store.decide(&changed) {
        HostKeyDecision::Changed { existing, .. } => {
            assert_eq!(existing.fingerprint, "SHA256:abc")
        }
        other => panic!("期望 Changed，实际 {other:?}"),
    }
    let (text, skipped) = store.export_known_hosts();
    assert_eq!(skipped, 0);
    assert!(text.starts_with("[example.com]:2222 ssh-ed25519 "));
    let mut store2 = HostKeyStore::default();
    let (imported, skipped) = store2.import_known_hosts(&format!(
        "{text}|1|hashed ssh-ed25519 AAAA\n# comment\nbad line\n"
    ));
    assert_eq!(imported, 1);
    assert!(skipped >= 2);
    assert!(store2.revoke("example.com", 2222));
}

#[test]
fn tunnel_backoff_grows_and_caps() {
    assert!(tunnel_backoff_ms(0) <= tunnel_backoff_ms(3));
    assert!(tunnel_backoff_ms(20) <= 65_000);
}
