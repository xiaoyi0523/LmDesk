use super::*;

#[tokio::test]
async fn unreachable_and_validation_error_paths() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("errors");
let state = app.state::<AppState>();

// Docker 不可达（127.0.0.1:1 拒绝连接）
let mut docker = Asset::new("docker", AssetKind::Docker);
docker.host = Some("127.0.0.1".into());
docker.port = Some(1);
assert!(docker_containers(state.clone(), docker.clone()).await.is_err());
assert!(docker_images(state.clone(), docker.clone()).await.is_err());
assert!(docker_networks(state.clone(), docker.clone()).await.is_err());
assert!(docker_volumes(state.clone(), docker.clone()).await.is_err());
assert!(docker_image_pull(state.clone(), docker.clone(), "nginx".into()).await.is_err());
assert!(docker_image_remove(state.clone(), docker.clone(), "nginx".into()).await.is_err());
assert!(docker_stats(state.clone(), docker.clone(), "abc".into()).await.is_err());
assert!(docker_network_create(state.clone(), docker.clone(), "net1".into()).await.is_err());
assert!(docker_network_remove(state.clone(), docker.clone(), "net1".into()).await.is_err());
assert!(docker_volume_create(state.clone(), docker.clone(), "vol1".into()).await.is_err());
assert!(docker_volume_remove(state.clone(), docker.clone(), "vol1".into()).await.is_err());
assert!(docker_container_action(state.clone(), docker.clone(), "abc".into(), "start".into()).await.is_err());
assert!(docker_container_logs(state.clone(), docker.clone(), "abc".into(), "10".into()).await.is_err());

// Redis 不可达（短超时）
let mut redis = Asset::new("redis", AssetKind::Redis);
redis.host = Some("127.0.0.1".into());
redis.port = Some(1);
redis.extra = serde_json::json!({ "timeout_ms": 300 });
assert!(redis_scan(state.clone(), redis.clone(), "*".into(), 0, 10).await.is_err());
assert!(redis_get(state.clone(), redis.clone(), "k".into()).await.is_err());
assert!(redis_set(state.clone(), redis.clone(), "k".into(), "v".into()).await.is_err());
assert!(redis_delete(state.clone(), redis.clone(), "k".into()).await.is_err());
assert!(redis_ttl(state.clone(), redis.clone(), "k".into()).await.is_err());
assert!(redis_stream_range(state.clone(), redis.clone(), "s".into(), 10).await.is_err());
assert!(redis_export(state.clone(), redis.clone(), "*".into()).await.is_err());
assert!(redis_import(state.clone(), redis.clone(), "{}".into()).await.is_err());

// FTP 缺主机 / 不可达
let ftp = Asset::new("ftp", AssetKind::Ftp);
assert!(ftp_list(ftp.clone(), None).await.is_err());
let mut ftp = ftp;
ftp.host = Some("127.0.0.1".into());
ftp.port = Some(1);
assert!(ftp_list(ftp.clone(), Some("/".into())).await.is_err());
assert!(ftp_mkdir(ftp.clone(), "/x".into()).await.is_err());
assert!(ftp_rename(ftp.clone(), "/a".into(), "/b".into()).await.is_err());
assert!(ftp_remove(ftp.clone(), "/a".into(), false, false).await.is_err());

// Telnet / 串口参数与不可达
let telnet = Asset::new("t", AssetKind::Telnet);
assert!(telnet_exec(telnet.clone(), "help".into(), None).await.is_err());
let mut telnet = telnet;
telnet.host = Some("127.0.0.1".into());
telnet.port = Some(1);
assert!(telnet_exec(telnet, "help".into(), None).await.is_err());
let serial = Asset::new("s", AssetKind::Serial);
assert!(serial_send(serial.clone(), "AT".into(), None).await.is_err());
let mut serial = serial;
serial.host = Some("/dev/lm-cov-no-such-port".into());
assert!(serial_send(serial, "AT".into(), None).await.is_err());

// 终端/exec 会话不存在
assert!(ssh_terminal_write(state.clone(), "nope".into(), "x".into()).await.is_err());
assert!(ssh_terminal_resize(state.clone(), "nope".into(), 80, 24).await.is_err());
ssh_terminal_close(state.clone(), "nope".into()).await.unwrap();
assert!(docker_exec_write(state.clone(), "nope".into(), "x".into()).await.is_err());
assert!(docker_exec_resize(state.clone(), "nope".into(), 80, 24).await.is_err());
docker_exec_close(state.clone(), "nope".into()).await.unwrap();

// Compose 命令层
let compose = dir.join("docker-compose.yml");
compose_write(compose.to_string_lossy().into_owned(), "services: {}\n".into()).unwrap();
assert_eq!(
    compose_read(compose.to_string_lossy().into_owned()).unwrap(),
    "services: {}\n"
);
assert!(compose_action(app.handle().clone(), state.clone(), compose.to_string_lossy().into_owned(), "bogus".into(), None, None).await.is_err());
assert!(compose_action(app.handle().clone(), state.clone(), dir.join("missing.yml").to_string_lossy().into_owned(), "up".into(), None, None).await.is_err());
assert!(compose_read(dir.join("missing.yml").to_string_lossy().into_owned()).is_err());

// 本地文件命令层
let sub = dir.join("sub");
local_mkdir(sub.to_string_lossy().into_owned()).unwrap();
std::fs::write(sub.join("a.txt"), b"hello").unwrap();
let entries = local_list_dir(Some(sub.to_string_lossy().into_owned())).unwrap();
assert!(entries.iter().any(|e| e.name == "a.txt"));
assert!(!local_list_dir(Some(String::new())).unwrap().is_empty(), "空路径列 HOME");
local_rename(
    sub.join("a.txt").to_string_lossy().into_owned(),
    sub.join("b.txt").to_string_lossy().into_owned(),
)
.unwrap();
local_remove(sub.join("b.txt").to_string_lossy().into_owned(), None).unwrap();
assert!(local_list_dir(Some(dir.join("missing").to_string_lossy().into_owned())).is_err());

// 导出/导入文件辅助
let out = dir.join("out.txt");
let (tmp, writer) = create_export_writer(&out.to_string_lossy()).unwrap();
assert_eq!(finish_export_writer(writer, tmp).unwrap(), 0);
assert!(create_export_writer(&dir.join("no-dir/x.txt").to_string_lossy()).is_err());
assert!(read_import_file(&dir.join("missing.txt").to_string_lossy(), None).is_err());
let bin = dir.join("bin.dat");
// UTF-16LE BOM + 奇数字节：自动检测后解码失败明确报错
std::fs::write(&bin, [0xff, 0xfe, 0x00]).unwrap();
assert!(read_import_file(&bin.to_string_lossy(), None).is_err());
// GBK 字节自动检测；显式 utf-8 则报错
std::fs::write(&bin, [0xD6, 0xD0, 0xCE, 0xC4]).unwrap();
assert_eq!(read_import_file(&bin.to_string_lossy(), None).unwrap(), "中文");
assert!(read_import_file(&bin.to_string_lossy(), Some("utf-8")).is_err());
std::fs::write(&bin, "文本内容").unwrap();
assert_eq!(read_import_file(&bin.to_string_lossy(), None).unwrap(), "文本内容");
let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cli_status_and_backup_now() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("backup");
let state = app.state::<AppState>();
let asset = Asset::new("备份测试", AssetKind::Sqlite);
asset_create(state.clone(), asset).unwrap();

let backup_dir = dir.join("backups");
let first = backup_now(state.clone(), backup_dir.to_string_lossy().into_owned()).unwrap();
assert!(PathBuf::from(&first).is_file(), "{first}");
assert!(first.contains("assets-backup-"), "{first}");
// 同一秒内第二次备份自动加序号不覆盖
let second = backup_now(state.clone(), backup_dir.to_string_lossy().into_owned()).unwrap();
assert_ne!(first, second);
assert!(PathBuf::from(&second).is_file());

let statuses = cli_status().await.unwrap();
// 首行 LmDesk CLI 本身 + 5 个常用工具
assert_eq!(statuses.len(), 6);
assert!(statuses[0].name.starts_with("LmDesk CLI"), "{}", statuses[0].name);
assert!(statuses.iter().any(|s| s.name == "ssh"));
for s in &statuses {
    if s.available {
        assert!(s.path.is_some(), "{}", s.name);
    } else {
        assert!(s.error.is_some(), "{}", s.name);
    }
}
// cli_version：正常版本输出 / 无输出报错
let sh = which_cli("sh").unwrap();
let _ = cli_version(&sh, &["--version"]);
let true_bin = which_cli("true").unwrap();
assert!(cli_version(&true_bin, &[]).is_err(), "true 无输出应报错");
let _ = std::fs::remove_dir_all(&dir);
}

/// 真 SSH 命令层集成：`LM_SSH_TEST=1` 时连 Altare，覆盖 ssh_exec/
/// metrics/sftp 命令与隧道启停全流程。
#[tokio::test]
async fn live_ssh_command_layer() {
use tauri::Manager as _;
if std::env::var("LM_SSH_TEST").ok().as_deref() != Some("1") {
    eprintln!("跳过 live_ssh_command_layer：未设置 LM_SSH_TEST=1");
    return;
}
let (app, dir) = unlocked_app("ssh-cmd");
let state = app.state::<AppState>();
let home = std::env::var("HOME").unwrap_or_default();
let mut asset = Asset::new("Altare", AssetKind::Ssh);
asset.host = Some("sg-sgp06.altare.global".into());
asset.port = Some(25540);
asset.username = Some("root".into());
asset.extra = serde_json::json!({ "private_key_path": format!("{home}/.ssh/id_ed25519") });
let asset = asset_create(state.clone(), asset).unwrap();

let out = ssh_exec(state.clone(), asset.clone(), "echo lm-cmd-ok".into()).await.unwrap();
assert_eq!(out.stdout.trim(), "lm-cmd-ok");
// 第二次走连接缓存
let out = ssh_exec(state.clone(), asset.clone(), "echo again".into()).await.unwrap();
assert_eq!(out.stdout.trim(), "again");
let metrics = ssh_metrics(state.clone(), asset.clone()).await.unwrap();
assert!(metrics.cpu_cores >= 1);
let entries = ssh_sftp_list(state.clone(), asset.clone(), "/tmp".into()).await.unwrap();
assert!(!entries.is_empty());

let pid = std::process::id();
let remote_dir = format!("/tmp/lm-cov-cmd-{pid}");
sftp_mkdir(state.clone(), asset.clone(), remote_dir.clone()).await.unwrap();
let remote_dir2 = format!("/tmp/lm-cov-cmd-{pid}-renamed");
sftp_rename(state.clone(), asset.clone(), remote_dir, remote_dir2.clone()).await.unwrap();
// 目录内建文件后用 sftp_remove 删文件，再 exec rmdir 清理目录
ssh_exec(state.clone(), asset.clone(), format!("touch {remote_dir2}/f.txt")).await.unwrap();
sftp_remove(state.clone(), asset.clone(), format!("{remote_dir2}/f.txt")).await.unwrap();
ssh_exec(state.clone(), asset.clone(), format!("rmdir {remote_dir2}")).await.unwrap();

// 隧道：本地转发启停 + 重复启动返回已运行 + 动态隧道
// 预占三个互不相同的空闲端口（隧道配置不允许 bind_port=0，
// 且刚停的隧道监听释放有延迟，复用同端口会撞 Address already in use）
let port_holders: Vec<_> = (0..3)
    .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
    .collect();
let ports: Vec<u16> = port_holders.iter().map(|l| l.local_addr().unwrap().port()).collect();
drop(port_holders);
let cfg = lm_core::TunnelConfig {
    name: "cov 本地隧道".into(),
    kind: "local".into(),
    ssh_asset_id: Some(asset.id.clone()),
    bind_host: "127.0.0.1".into(),
    bind_port: ports[0],
    target_host: Some("127.0.0.1".into()),
    target_port: Some(3306),
    ..Default::default()
};
let cfg = tunnel_create(state.clone(), cfg).unwrap();
let status = tunnel_start(app.handle().clone(), state.clone(), cfg.id.clone()).await.unwrap();
assert!(status.running);
assert!(status.local_addr.is_some());
let status = tunnel_start(app.handle().clone(), state.clone(), cfg.id.clone()).await.unwrap();
assert!(status.running, "重复启动应返回已运行状态");
let statuses = tunnel_status(state.clone()).unwrap();
assert!(statuses.iter().any(|s| s.id == cfg.id && s.running));
let status = tunnel_stop(state.clone(), cfg.id.clone()).unwrap();
assert!(!status.running);
// 删除运行中的隧道先停再删（停后监听释放是异步的，同端口重启需等释放）
let mut restarted = false;
for _ in 0..20 {
    if tunnel_start(app.handle().clone(), state.clone(), cfg.id.clone()).await.is_ok() {
        restarted = true;
        break;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}
assert!(restarted, "停后 2 秒内同端口应能重启");
assert!(tunnel_delete(state.clone(), cfg.id.clone()).unwrap());
assert!(tunnel_list(state.clone()).unwrap().is_empty());

let cfg = lm_core::TunnelConfig {
    name: "cov 动态隧道".into(),
    kind: "dynamic".into(),
    ssh_asset_id: Some(asset.id.clone()),
    bind_host: "127.0.0.1".into(),
    bind_port: ports[1],
    ..Default::default()
};
let cfg = tunnel_create(state.clone(), cfg).unwrap();
let status = tunnel_start(app.handle().clone(), state.clone(), cfg.id.clone()).await.unwrap();
assert!(status.running);
tunnel_stop(state.clone(), cfg.id.clone()).unwrap();
tunnel_delete(state.clone(), cfg.id.clone()).unwrap();

// 隧道启动错误路径：配置不存在 / 未绑定 / 绑定连接不存在
assert!(tunnel_start(app.handle().clone(), state.clone(), "no-such-id".into()).await.is_err());
let cfg = lm_core::TunnelConfig {
    name: "未绑定".into(),
    kind: "local".into(),
    bind_host: "127.0.0.1".into(),
    bind_port: ports[2],
    target_host: Some("127.0.0.1".into()),
    target_port: Some(3306),
    ..Default::default()
};
let cfg = tunnel_create(state.clone(), cfg).unwrap();
assert!(tunnel_start(app.handle().clone(), state.clone(), cfg.id.clone()).await.is_err());
let mut cfg2 = cfg.clone();
cfg2.ssh_asset_id = Some("no-such-asset".into());
let cfg2 = tunnel_update(app.handle().clone(), state.clone(), cfg2).await.unwrap();
assert!(tunnel_start(app.handle().clone(), state.clone(), cfg2.id.clone()).await.is_err());
let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn transfer_registry_and_remote_op_validation() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("transfer-registry");
let state = app.state::<AppState>();
// 未知 id 取消返回 false
assert!(!transfer_cancel(state.clone(), "nope".into()).unwrap());
// 注册 -> 重复 id 报错 -> 取消命中 -> drop 注销后 false
let guard = TransferGuard::register(state.inner(), Some("t1".into())).unwrap();
assert!(TransferGuard::register(state.inner(), Some("t1".into())).is_err());
assert!(transfer_cancel(state.clone(), "t1".into()).unwrap());
assert!(guard.cancel.as_ref().unwrap().is_cancelled());
drop(guard);
assert!(!transfer_cancel(state.clone(), "t1".into()).unwrap());
// 无 id 不注册
let guard = TransferGuard::register(state.inner(), None).unwrap();
assert!(guard.cancel.is_none());
drop(guard);

// remote_file_op 参数校验在连接前：坏 op/格式/缺目标直接报错，
// 不会去连这个不可达的 SSH 地址。
let mut asset = Asset::new("不可达", AssetKind::Ssh);
asset.host = Some("127.0.0.1".into());
asset.port = Some(1);
asset.username = Some("root".into());
asset.password = Some("x".into());
for (op, from, to, format, level) in [
    ("bogus", "/a", None, None, None),
    ("move", "/a", None, None, None),
    ("compress", "/a", None, Some("rar".to_string()), None),
    ("compress", "/a", None, Some("zip".to_string()), Some(99)),
    ("decompress", "/a.rar", None, None, None),
] {
    let err = remote_file_op(
        state.clone(),
        asset.clone(),
        op.into(),
        from.into(),
        to,
        None,
        None,
        Some(true),
        format,
        level,
    )
    .await
    .unwrap_err();
    assert!(
        !err.contains("连接被拒绝") && !err.contains("Connection refused"),
        "{op} 应在连接前校验失败，实际: {err}"
    );
}
let _ = std::fs::remove_dir_all(&dir);
}
/// 本地终端命令层真跑：保存连接不再报错、PTY echo/pwd/初始命令、
/// resize/write/close 与未知会话报错、探活校验。
#[tokio::test]
async fn local_terminal_command_layer() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("local-terminal");
let state = app.state::<AppState>();
let work = dir.join("work");
std::fs::create_dir_all(&work).unwrap();
std::fs::write(work.join("hello.txt"), "hi").unwrap();

let shell = if cfg!(windows) {
    std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
} else {
    "/bin/sh".to_string()
};
let mut asset = Asset::new("本地终端", AssetKind::LocalTerminal);
asset.extra = serde_json::json!({"config": {
    "shell": shell,
    "workDir": work.to_string_lossy(),
    "initCommands": "echo lm-cmd-init-ok",
}});
// 保存连接：local_terminal 类型真落盘并可读回
let created = asset_create(state.clone(), asset.clone()).unwrap();
assert_eq!(created.kind, AssetKind::LocalTerminal);
let listed = asset_list(state.clone(), None).unwrap();
assert!(listed.iter().any(|a| a.id == created.id && a.kind == AssetKind::LocalTerminal));

// 探活（测试连接）：Shell+工作路径有效应通过，坏 Shell 应报错
probe_asset(state.inner(), &created).await.unwrap();
let mut bad = created.clone();
bad.extra = serde_json::json!({"config": {"shell": "/no/such/shell-xyz"}});
assert!(probe_asset(state.inner(), &bad).await.is_err());

// 打开真 PTY，事件回调收集输出
let (tx, rx) = std::sync::mpsc::channel::<TerminalData>();
let opened = local_terminal_open_inner(state.inner(), &created, 80, 24, move |d| {
    let _ = tx.send(d);
})
.unwrap();
let session_id = opened["session_id"].as_str().unwrap().to_string();
assert_eq!(opened["work_dir"].as_str().unwrap(), work.to_string_lossy().as_ref());

#[cfg(windows)]
local_terminal_write(state.clone(), session_id.clone(), "echo lm-cmd-echo-ok\r\ncd\r\n".into()).unwrap();
#[cfg(not(windows))]
local_terminal_write(state.clone(), session_id.clone(), "echo lm-cmd-echo-ok\rpwd\r".into()).unwrap();
local_terminal_resize(state.clone(), session_id.clone(), 120, 40).unwrap();

let mut out = String::new();
let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
while std::time::Instant::now() < deadline
    && !(out.contains("lm-cmd-init-ok") && out.contains("lm-cmd-echo-ok") && out.contains("work"))
{
    if let Ok(d) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
        assert_eq!(d.session_id, session_id);
        out.push_str(&d.data);
    }
}
assert!(out.contains("lm-cmd-init-ok"), "初始命令输出缺失: {out:?}");
assert!(out.contains("lm-cmd-echo-ok"), "echo 输出缺失: {out:?}");
assert!(out.contains("work"), "pwd 应在工作路径下: {out:?}");

// 文件面板联动后端：本地文件列表能看到工作目录文件；打开不存在目录明确报错
let entries = local_list_dir(Some(work.to_string_lossy().into_owned())).unwrap();
assert!(entries.iter().any(|e| e.name == "hello.txt"));
assert!(local_terminal_open_dir("/no/such/dir-xyz".into()).is_err());

// 关闭后会话移除，再写报错；重复关闭无副作用；未知会话 resize 报错
local_terminal_close(state.clone(), session_id.clone()).unwrap();
assert!(local_terminal_write(state.clone(), session_id.clone(), "x".into()).is_err());
local_terminal_close(state.clone(), session_id).unwrap();
assert!(local_terminal_resize(state.clone(), "nope".into(), 80, 24).is_err());
let _ = std::fs::remove_dir_all(&dir);
}
