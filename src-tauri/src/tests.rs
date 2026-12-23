//! 命令层单测（由 lib.rs 拆出）。

use super::*;

mod basic;
mod crash_log;
mod commands;
mod mcp;
mod assets;
mod sqlite;
mod misc;
mod coverage_more;
fn temp_dir(tag: &str) -> PathBuf {
static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
let dir = std::env::temp_dir().join(format!(
    "lmdesk-cov-{tag}-{}-{n}",
    std::process::id()
));
let _ = std::fs::remove_dir_all(&dir);
std::fs::create_dir_all(&dir).unwrap();
dir
}

fn app_state(store: Option<AssetStore>) -> AppState {
let state = AppState::new();
*state.store.lock().unwrap() = store;
state
}

/// 用 Tauri MockRuntime 构造命令层 State（不起真窗口），
/// 命令函数可直接调用；返回的 App 必须活到测试结束。
fn mock_app(state: AppState) -> tauri::App<tauri::test::MockRuntime> {
tauri::test::mock_builder()
    .manage(state)
    .build(tauri::test::mock_context(tauri::test::noop_assets()))
    .unwrap()
}

fn unlocked_app(tag: &str) -> (tauri::App<tauri::test::MockRuntime>, PathBuf) {
let dir = temp_dir(tag);
let store = AssetStore::open(&dir.join("assets.db"), "cov-master-pw").unwrap();
(mock_app(app_state(Some(store))), dir)
}


/// Altare 真环境：数据库经 SSH 隧道（及代理+隧道链式）连接。
/// 凭据只从环境读（source ~/.lmdesk-test-env），默认忽略：
/// cargo test -p lmdesk-app db_transport_altare -- --ignored --nocapture
#[tokio::test]
#[ignore]
async fn db_transport_altare_tunnel_and_proxy_chain() {
use tauri::Manager as _;
let env = |k: &str| std::env::var(k).unwrap_or_default();
let (app, dir) = unlocked_app("db-transport-altare");
let state = app.state::<AppState>();
let mut ssh = Asset::new("Altare SSH", AssetKind::Ssh);
ssh.host = Some("sg-sgp06.altare.global".into());
ssh.port = Some(25540);
ssh.username = Some("root".into());
ssh.extra = serde_json::json!({"private_key_path": format!("{}/.ssh/id_ed25519", env("HOME"))});
let ssh = asset_create(state.clone(), ssh).unwrap();

let mk = |name: &str, kind: AssetKind, port: u16, user: Option<&str>, pw: String, db: Option<&str>| {
    let mut a = Asset::new(name, kind);
    a.host = Some("127.0.0.1".into());
    a.port = Some(port);
    a.username = user.map(str::to_string);
    a.password = Some(pw).filter(|p| !p.is_empty());
    a.database = db.map(str::to_string);
    a.extra = serde_json::json!({"config": {
        "sshTunnelEnabled": true, "sshTunnel": ssh.id, "timeout": 15
    }});
    a
};
let cases = vec![
    mk("MySQL 隧道", AssetKind::Mysql, 3306, Some("lmtest"), env("LM_MYSQL_PW"), Some("lmtest")),
    mk("PG 隧道", AssetKind::Postgres, 5432, Some("lmtest"), env("LM_PG_PW"), Some("lmtest")),
    mk("Redis 隧道", AssetKind::Redis, 6379, None, env("LM_REDIS_PW"), None),
    mk("Mongo 隧道", AssetKind::Mongo, 27017, Some("lmtest"), env("LM_MONGO_PW"), Some("admin")),
];
for asset in cases {
    let asset = asset_create(state.clone(), asset).unwrap();
    let params = resolve_db_params(state.inner(), &asset).await.unwrap();
    assert_eq!(params.host.as_deref(), Some("127.0.0.1"));
    assert!(params.transport_resolved(), "{params:?}");
    assert_ne!(params.port, asset.port, "应改写为本地转发端口");
    // 复用同一本地端口
    let again = resolve_db_params(state.inner(), &asset).await.unwrap();
    assert_eq!(again.port, params.port);
    db_test_connection(state.clone(), asset.clone()).await
        .unwrap_or_else(|e| panic!("{} 经隧道连接失败: {e}", asset.name));
    println!("[PASS] {} 经 SSH 隧道连接（本地端口 {:?}）", asset.name, params.port);
}

// 链式：本地 SOCKS5 代理 -> SSH 主机 -> 隧道 -> MySQL
let proxy_port = spawn_socks5_forwarder().await;
let mut chained = mk("MySQL 代理链", AssetKind::Mysql, 3306, Some("lmtest"), env("LM_MYSQL_PW"), Some("lmtest"));
chained.extra = serde_json::json!({"config": {
    "sshTunnelEnabled": true, "sshTunnel": ssh.id, "timeout": 15,
    "proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": proxy_port,
    "proxyTimeout": 10
}});
let chained = asset_create(state.clone(), chained).unwrap();
db_test_connection(state.clone(), chained).await
    .unwrap_or_else(|e| panic!("代理+隧道链式连接失败: {e}"));
println!("[PASS] MySQL 经 SOCKS5 代理+SSH 隧道链式连接");
let _ = std::fs::remove_dir_all(&dir);
}

/// 测试用极简 SOCKS5 转发器（无认证，域名/IPv4），返回监听端口。
async fn spawn_socks5_forwarder() -> u16 {
use tokio::io::{AsyncReadExt, AsyncWriteExt};
let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
let port = listener.local_addr().unwrap().port();
tokio::spawn(async move {
    loop {
        let Ok((mut client, _)) = listener.accept().await else { break };
        tokio::spawn(async move {
            let mut head = [0u8; 2];
            if client.read_exact(&mut head).await.is_err() { return; }
            let mut methods = vec![0u8; head[1] as usize];
            if client.read_exact(&mut methods).await.is_err() { return; }
            if client.write_all(&[0x05, 0x00]).await.is_err() { return; }
            let mut req = [0u8; 4];
            if client.read_exact(&mut req).await.is_err() { return; }
            let host = match req[3] {
                0x01 => {
                    let mut ip = [0u8; 4];
                    if client.read_exact(&mut ip).await.is_err() { return; }
                    std::net::Ipv4Addr::from(ip).to_string()
                }
                0x03 => {
                    let mut len = [0u8; 1];
                    if client.read_exact(&mut len).await.is_err() { return; }
                    let mut name = vec![0u8; len[0] as usize];
                    if client.read_exact(&mut name).await.is_err() { return; }
                    String::from_utf8_lossy(&name).into_owned()
                }
                _ => return,
            };
            let mut port_buf = [0u8; 2];
            if client.read_exact(&mut port_buf).await.is_err() { return; }
            let target_port = u16::from_be_bytes(port_buf);
            match tokio::net::TcpStream::connect((host.as_str(), target_port)).await {
                Ok(mut upstream) => {
                    let _ = client.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0]).await;
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                }
                Err(_) => {
                    let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
                }
            }
        });
    }
});
port
}

