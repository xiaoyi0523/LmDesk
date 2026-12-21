//! 本机服务扫描：一键发现当前设备安装/运行的 MySQL、Docker、Redis 等本地服务。
//!
//! 三路扫描合并去重：
//! 1. 端口探测：只连 127.0.0.1 常见端口，做协议握手识别服务与版本
//!    （MySQL 握手包、Redis PING/INFO、SSH/FTP banner、HTTP 类服务 GET、
//!    PostgreSQL SSLRequest、SQLServer TDS PreLogin、Cassandra OPTIONS、
//!    MongoDB OP_MSG buildInfo）；
//! 2. 系统服务列表：Linux systemctl / macOS launchctl / Windows sc query，
//!    装了未启动也列出；
//! 3. 进程与配置文件：进程名匹配 + my.cnf/redis.conf 等常见路径读真实端口，
//!    配置端口与默认不同时追加探测。
//! 另查 Docker 本地 socket（unix socket 发 HTTP /version；Windows 命名管道查存在性）。
//!
//! 边界：只扫 127.0.0.1，不扫局域网；结果只回前端，不上传任何地方。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(450);
const IO_TIMEOUT: Duration = Duration::from_millis(900);
const CMD_TIMEOUT: Duration = Duration::from_secs(4);

/// 一条扫描结果（前端卡片 + 一键导入的全部信息）。
#[derive(Debug, Clone, Serialize)]
pub struct LocalService {
    /// 连接种类（与 lm-core AssetKind 的 snake_case 一致，前端导入直接用）。
    pub kind: String,
    /// 展示名，如 MySQL / MariaDB / PostgreSQL。
    pub display_name: String,
    /// 版本（协议 banner/握手读到的才有，读不到为 None，不编造）。
    pub version: Option<String>,
    /// 主机：TCP 服务为 127.0.0.1；Docker socket 为 socket 路径。
    pub host: String,
    /// 端口；Docker socket / 未启动且端口未知时为 None。
    pub port: Option<u16>,
    /// running（端口应答/进程在跑/服务 active）| installed（装了未启动）。
    pub status: String,
    /// confirmed（协议握手确认）| probable（端口开但未确认/进程推断）| installed。
    pub confidence: String,
    /// 来源：端口探测 / 系统服务 / 进程 / 配置文件 / Docker Socket。
    pub sources: Vec<String>,
    /// 补充说明（banner 摘要、服务单元名、配置文件路径等）。
    pub detail: Option<String>,
    /// 导入时预填的默认用户名。
    pub default_username: Option<String>,
    /// 已存在同 kind+host+port 的连接时填其名称，前端标注不重复导入。
    pub existing_asset_name: Option<String>,
}

impl LocalService {
    fn new(kind: &str, display_name: &str) -> Self {
        LocalService {
            kind: kind.into(),
            display_name: display_name.into(),
            version: None,
            host: "127.0.0.1".into(),
            port: None,
            status: "installed".into(),
            confidence: "installed".into(),
            sources: Vec::new(),
            detail: None,
            default_username: default_username(kind).map(|s| s.to_string()),
            existing_asset_name: None,
        }
    }
    fn add_source(&mut self, s: &str) {
        if !self.sources.iter().any(|x| x == s) {
            self.sources.push(s.into());
        }
    }
    /// 合并键：同种类同端口（Docker socket 按路径）视为同一服务。
    fn merge_key(&self) -> String {
        if self.kind == "docker" && self.port.is_none() {
            format!("docker-socket:{}", self.host)
        } else {
            format!("{}:{}", self.kind, self.port.unwrap_or(0))
        }
    }
}

fn default_username(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "mysql" | "doris" | "starrocks" => "root",
        "postgres" => "postgres",
        "sql_server" => "sa",
        "clickhouse" => "default",
        "elasticsearch" => "elastic",
        "cassandra" => "cassandra",
        "tdengine" => "root",
        "ssh" => return None, // 本机用户名前端留空让用户填
        _ => return None,
    })
}

/// 待探测端口表：(kind, 展示名, 端口)。
fn probe_targets() -> Vec<(&'static str, &'static str, u16)> {
    vec![
        ("mysql", "MySQL", 3306),
        ("postgres", "PostgreSQL", 5432),
        ("redis", "Redis", 6379),
        ("mongo", "MongoDB", 27017),
        ("sql_server", "SQLServer", 1433),
        ("clickhouse", "ClickHouse", 8123),
        ("clickhouse", "ClickHouse", 9000),
        ("elasticsearch", "Elasticsearch", 9200),
        ("cassandra", "Cassandra", 9042),
        ("doris", "Doris / StarRocks", 9030),
        ("tdengine", "TDengine", 6030),
        ("tdengine", "TDengine", 6041),
        ("docker", "Docker", 2375),
        ("docker", "Docker", 2376),
        ("ssh", "SSH", 22),
        ("ftp", "FTP", 21),
        ("telnet", "Telnet", 23),
    ]
}

mod protocol;
pub use protocol::*;
mod probe;
pub(crate) use probe::*;
mod system;
pub use system::*;
mod entry;
pub use entry::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_handshake_parse_and_classify() {
        // 构造握手包：包头 4 + protocol 10 + "8.0.46\0" + ...
        let mut pkt = vec![0u8; 4];
        pkt.push(10);
        pkt.extend_from_slice(b"8.0.46\0");
        pkt.extend_from_slice(&[1, 0, 0, 0]);
        assert_eq!(parse_mysql_handshake(&pkt).as_deref(), Some("8.0.46"));
        assert_eq!(classify_mysql_family("8.0.46", 3306), ("mysql", "MySQL"));
        assert_eq!(
            classify_mysql_family("10.11.6-MariaDB", 3306),
            ("mysql", "MariaDB")
        );
        assert_eq!(classify_mysql_family("5.7.99", 9030).1, "Doris / StarRocks");
        assert_eq!(classify_mysql_family("2.1.0-doris", 9030), ("doris", "Doris"));
        // ERR 包
        let err = [5, 0, 0, 0, 0xff, 0x15, 0x04];
        assert_eq!(parse_mysql_handshake(&err).as_deref(), Some(""));
        // 非 MySQL 数据
        assert_eq!(parse_mysql_handshake(b"SSH-2.0-OpenSSH"), None);
        assert_eq!(parse_mysql_handshake(&[1, 2]), None);
    }

    #[test]
    fn banner_and_info_parse() {
        assert_eq!(
            parse_ssh_banner("SSH-2.0-OpenSSH_9.6\r\n").as_deref(),
            Some("2.0-OpenSSH_9.6")
        );
        assert_eq!(parse_ssh_banner("220 hi"), None);
        assert_eq!(parse_ftp_banner("220 (vsFTPd 3.0.5)\r\n").as_deref(), Some("vsFTPd 3.0.5"));
        assert_eq!(parse_ftp_banner("SSH-2.0-x"), None);
        assert_eq!(
            parse_redis_info("# Server\r\nredis_version:7.2.4\r\nredis_mode:standalone\r\n").as_deref(),
            Some("7.2.4")
        );
        assert_eq!(parse_redis_info("-NOAUTH Authentication required."), None);
    }

    #[test]
    fn http_version_parse() {
        let es = r#"{"name":"node-1","cluster_name":"es","version":{"number":"8.11.0"},"tagline":"You Know, for Search"}"#;
        assert_eq!(parse_http_version("elasticsearch", es).as_deref(), Some("8.11.0"));
        let dk = r#"{"Version":"24.0.7","ApiVersion":"1.43"}"#;
        assert_eq!(parse_http_version("docker", dk).as_deref(), Some("24.0.7"));
        assert_eq!(parse_http_version("docker", "not json"), None);
    }

    #[test]
    fn tds_and_cassandra_and_mongo_parse() {
        // TDS PreLogin 应答：type 0x04 + 包头 7 + VERSION 选项 offset=11 len=6 + terminator + 数据
        let mut pkt = vec![0x04, 0x01, 0x00, 0x15, 0x00, 0x00, 0x01, 0x00];
        pkt.extend_from_slice(&[0x00, 0x00, 0x06, 0x00, 0x06, 0xff]);
        pkt.extend_from_slice(&[16, 0, 0x03, 0xe8, 0, 0]); // 16.0.1000
        assert_eq!(parse_tds_prelogin(&pkt).as_deref(), Some("16.0.1000"));
        assert_eq!(parse_tds_prelogin(b"SSH-2.0"), None);

        assert!(is_cassandra_frame(&[0x84, 0, 0, 0, 0x06, 0, 0, 0, 0]));
        assert!(!is_cassandra_frame(&[0x04, 0, 0, 0, 0x05, 0, 0, 0, 0]));

        // Mongo OP_MSG 应答含 BSON version 字符串
        let mut msg = vec![0u8; 16];
        msg[12..16].copy_from_slice(&2013i32.to_le_bytes());
        msg.extend_from_slice(&[0, 0, 0, 0, 0]);
        msg.extend_from_slice(b"\x02version\x00");
        msg.extend_from_slice(&6i32.to_le_bytes());
        msg.extend_from_slice(b"7.0.5\0");
        assert!(is_mongo_opmsg(&msg));
        assert_eq!(parse_mongo_version(&msg).as_deref(), Some("7.0.5"));
    }

    #[test]
    fn config_port_parse() {
        assert_eq!(parse_config_port("[mysqld]\nport = 3307\n", &["port"]), Some(3307));
        assert_eq!(parse_config_port("bind 127.0.0.1\nport 6380\n", &["port"]), Some(6380));
        assert_eq!(parse_config_port("net:\n  port: 27018\n", &["port"]), Some(27018));
        assert_eq!(
            parse_config_port("<clickhouse><http_port>8124</http_port></clickhouse>", &["http_port"]),
            Some(8124)
        );
        assert_eq!(parse_config_port("# port = 3306\n", &["port"]), None);
        assert_eq!(parse_config_port("protected-mode yes\n", &["port"]), None);
    }

    #[test]
    fn service_keyword_match() {
        assert_eq!(match_service_keyword("mysql").unwrap().0, "mysql");
        assert_eq!(match_service_keyword("mariadb").unwrap().1, "MariaDB");
        assert_eq!(match_service_keyword("postgresql@16-main").unwrap().0, "postgres");
        assert_eq!(match_service_keyword("homebrew.mxcl.redis").unwrap().0, "redis");
        assert_eq!(match_service_keyword("docker").unwrap().0, "docker");
        assert_eq!(match_service_keyword("cron"), None);
    }

    /// mock 监听端口验识别逻辑：起假 Redis/MySQL/SSH 服务，probe 应确认。
    #[tokio::test]
    async fn probe_mock_services() {
        use tokio::net::TcpListener;
        // 假 Redis
        let redis = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redis_port = redis.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = redis.accept().await {
                let mut b = [0u8; 64];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(b"+PONG\r\n").await;
                let _ = s.read(&mut b).await;
                let _ = s
                    .write_all(b"$45\r\n# Server\r\nredis_version:7.2.4\r\nredis_mode:x\r\n")
                    .await;
            }
        });
        let svc = probe_port("redis", "Redis", redis_port).await.expect("redis 应答");
        assert_eq!(svc.confidence, "confirmed");
        assert_eq!(svc.version.as_deref(), Some("7.2.4"));
        assert_eq!(svc.status, "running");

        // 假 MySQL 握手
        let mysql = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mysql_port = mysql.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = mysql.accept().await {
                let mut pkt = vec![0u8; 4];
                pkt.push(10);
                pkt.extend_from_slice(b"8.0.46\0");
                pkt.extend_from_slice(&[1, 0, 0, 0, 0]);
                let _ = s.write_all(&pkt).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        });
        let svc = probe_port("mysql", "MySQL", mysql_port).await.expect("mysql 应答");
        assert_eq!(svc.confidence, "confirmed");
        assert_eq!(svc.version.as_deref(), Some("8.0.46"));

        // 假 SSH banner
        let ssh = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssh_port = ssh.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = ssh.accept().await {
                let _ = s.write_all(b"SSH-2.0-OpenSSH_9.6\r\n").await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        });
        let svc = probe_port("ssh", "SSH", ssh_port).await.expect("ssh 应答");
        assert_eq!(svc.confidence, "confirmed");
        assert_eq!(svc.version.as_deref(), Some("2.0-OpenSSH_9.6"));

        // 无监听端口 → None（绑后立刻释放拿一个大概率空闲端口）
        let tmp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let free_port = tmp.local_addr().unwrap().port();
        drop(tmp);
        assert!(probe_port("redis", "Redis", free_port).await.is_none());
    }
}
