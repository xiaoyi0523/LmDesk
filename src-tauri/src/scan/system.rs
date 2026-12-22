use super::*;

// ---------------------------------------------------------------------------
// 系统服务 / 进程 / 配置文件
// ---------------------------------------------------------------------------

/// 服务单元名/进程名 → (kind, 展示名, 默认端口)。顺序即匹配优先级。
pub(crate) fn service_keywords() -> Vec<(&'static [&'static str], &'static str, &'static str, Option<u16>)> {
    vec![
        (&["mariadb"], "mysql", "MariaDB", Some(3306)),
        (&["mysql"], "mysql", "MySQL", Some(3306)),
        (&["postgresql", "postgres", "pgsql"], "postgres", "PostgreSQL", Some(5432)),
        (&["redis"], "redis", "Redis", Some(6379)),
        (&["mongod", "mongodb"], "mongo", "MongoDB", Some(27017)),
        (&["mssql", "sqlserver", "sqlservr"], "sql_server", "SQLServer", Some(1433)),
        (&["clickhouse"], "clickhouse", "ClickHouse", Some(8123)),
        (&["elasticsearch"], "elasticsearch", "Elasticsearch", Some(9200)),
        (&["cassandra"], "cassandra", "Cassandra", Some(9042)),
        (&["starrocks"], "starrocks", "StarRocks", Some(9030)),
        (&["doris"], "doris", "Doris", Some(9030)),
        (&["taosd", "tdengine"], "tdengine", "TDengine", Some(6030)),
        (&["docker", "dockerd", "containerd"], "docker", "Docker", None),
        (&["sshd", "openssh"], "ssh", "SSH", Some(22)),
        (&["vsftpd", "proftpd", "pure-ftpd", "ftp"], "ftp", "FTP", Some(21)),
        (&["telnet"], "telnet", "Telnet", Some(23)),
    ]
}

pub fn match_service_keyword(name: &str) -> Option<(&'static str, &'static str, Option<u16>)> {
    let lower = name.to_ascii_lowercase();
    for (keys, kind, display, port) in service_keywords() {
        if keys.iter().any(|k| lower.contains(k)) {
            return Some((kind, display, port));
        }
    }
    None
}

pub(crate) async fn run_cmd(program: &str, args: &[&str]) -> String {
    let fut = tokio::process::Command::new(program).args(args).output();
    match tokio::time::timeout(CMD_TIMEOUT, fut).await {
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout).to_string(),
        _ => String::new(),
    }
}

/// 系统服务列表：返回 (单元名, 是否运行)。
pub(crate) async fn system_services() -> Vec<(String, bool)> {
    let mut out = Vec::new();
    #[cfg(target_os = "linux")]
    {
        // 已安装单元
        let units = run_cmd(
            "systemctl",
            &["list-unit-files", "--type=service", "--no-legend", "--no-pager"],
        )
        .await;
        let running = run_cmd(
            "systemctl",
            &["list-units", "--type=service", "--state=running", "--no-legend", "--no-pager"],
        )
        .await;
        let running_names: Vec<String> = running
            .lines()
            .filter_map(|l| l.split_whitespace().next().map(|s| s.trim_end_matches(".service").to_string()))
            .collect();
        for line in units.lines() {
            if let Some(name) = line.split_whitespace().next() {
                let name = name.trim_end_matches(".service").to_string();
                let is_running = running_names.contains(&name);
                out.push((name, is_running));
            }
        }
        // 容器/无 systemd 环境 systemctl 无输出时退回 /etc/init.d
        if out.is_empty() {
            if let Ok(rd) = std::fs::read_dir("/etc/init.d") {
                for e in rd.flatten() {
                    out.push((e.file_name().to_string_lossy().to_string(), false));
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let list = run_cmd("launchctl", &["list"]).await;
        for line in list.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 {
                // PID 非 "-" 表示在跑
                out.push((parts[2].to_string(), parts[0] != "-"));
            }
        }
        for dir in ["/Library/LaunchDaemons", "/opt/homebrew/etc", "/usr/local/etc"] {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.ends_with(".plist") {
                        out.push((name.trim_end_matches(".plist").to_string(), false));
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        // 语言无关（审计四-29）：PowerShell Get-Service 的 Name/Status 结构化
        // 输出（Status 枚举数值 4=Running），不解析 sc 的本地化标签；
        // PowerShell 不可用时退回注册表 Services 子键名（同样与语言无关，
        // 运行状态未知按未启动标注）。
        let text = run_cmd(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "Get-Service | Select-Object Name,Status | ConvertTo-Json -Compress",
            ],
        )
        .await;
        out = parse_windows_services_json(&text);
        if out.is_empty() {
            let reg = run_cmd(
                "reg",
                &["query", r"HKLM\SYSTEM\CurrentControlSet\Services"],
            )
            .await;
            out = parse_windows_services_registry(&reg);
        }
    }
    out
}

/// 解析 Get-Service JSON：[{"Name":"MySQL80","Status":4},...]，Status 数值
/// 4=Running（也兼容字符串 "Running"）。纯函数，中文 Windows 同样成立。
pub fn parse_windows_services_json(text: &str) -> Vec<(String, bool)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return Vec::new();
    };
    let items: Vec<&serde_json::Value> = match &value {
        serde_json::Value::Array(a) => a.iter().collect(),
        serde_json::Value::Object(_) => vec![&value],
        _ => Vec::new(),
    };
    items
        .into_iter()
        .filter_map(|item| {
            let name = item.get("Name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let running = match item.get("Status") {
                Some(serde_json::Value::Number(n)) => n.as_i64() == Some(4),
                Some(serde_json::Value::String(t)) => t.eq_ignore_ascii_case("Running"),
                _ => false,
            };
            Some((name, running))
        })
        .collect()
}

/// 解析 reg query Services 输出：子键路径末段即服务名（语言无关）。
pub fn parse_windows_services_registry(text: &str) -> Vec<(String, bool)> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.contains(r"\Services\"))
        .filter_map(|l| l.rsplit('\\').next().map(str::trim))
        .filter(|name| !name.is_empty() && *name != "Services")
        .map(|name| (name.to_string(), false))
        .collect()
}

/// 进程名列表（去重）。
pub(crate) async fn process_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    #[cfg(target_os = "linux")]
    {
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) {
                        let comm = comm.trim().to_string();
                        if !comm.is_empty() && !names.contains(&comm) {
                            names.push(comm);
                        }
                    }
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let text = run_cmd("ps", &["-axo", "comm="]).await;
        for line in text.lines() {
            let base = Path::new(line.trim())
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if !base.is_empty() && !names.contains(&base) {
                names.push(base);
            }
        }
    }
    #[cfg(windows)]
    {
        let text = run_cmd("tasklist", &["/fo", "csv", "/nh"]).await;
        for line in text.lines() {
            if let Some(first) = line.split(',').next() {
                let name = first.trim_matches('"').trim_end_matches(".exe").to_string();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// 配置文件候选：(kind, 展示名, 路径列表, 端口键名)。
pub(crate) fn config_candidates() -> Vec<(&'static str, &'static str, Vec<PathBuf>, &'static [&'static str])> {
    let home = crate::settings_backend::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    let p = |s: &str| PathBuf::from(s.replace('~', &home));
    vec![
        ("mysql", "MySQL", vec![p("/etc/my.cnf"), p("/etc/mysql/my.cnf"), p("/etc/mysql/mysql.conf.d/mysqld.cnf"), p("/opt/homebrew/etc/my.cnf"), p("/usr/local/etc/my.cnf"), p("~/.my.cnf")], &["port"]),
        ("postgres", "PostgreSQL", vec![p("/etc/postgresql/postgresql.conf"), p("/var/lib/pgsql/data/postgresql.conf"), p("/opt/homebrew/var/postgresql/postgresql.conf"), p("/usr/local/var/postgres/postgresql.conf")], &["port"]),
        ("redis", "Redis", vec![p("/etc/redis/redis.conf"), p("/etc/redis.conf"), p("/opt/homebrew/etc/redis.conf"), p("/usr/local/etc/redis.conf")], &["port"]),
        ("mongo", "MongoDB", vec![p("/etc/mongod.conf"), p("/opt/homebrew/etc/mongod.conf"), p("/usr/local/etc/mongod.conf")], &["port"]),
        ("clickhouse", "ClickHouse", vec![p("/etc/clickhouse-server/config.xml")], &["http_port", "tcp_port"]),
        ("elasticsearch", "Elasticsearch", vec![p("/etc/elasticsearch/elasticsearch.yml"), p("/opt/homebrew/etc/elasticsearch/elasticsearch.yml")], &["http.port"]),
        ("cassandra", "Cassandra", vec![p("/etc/cassandra/cassandra.yaml"), p("/opt/homebrew/etc/cassandra/cassandra.yaml")], &["native_transport_port"]),
        ("doris", "Doris", vec![p("/opt/doris/fe/conf/fe.conf"), p("/etc/doris/fe.conf")], &["query_port"]),
        ("starrocks", "StarRocks", vec![p("/opt/starrocks/fe/conf/fe.conf"), p("/etc/starrocks/fe.conf")], &["query_port"]),
        ("tdengine", "TDengine", vec![p("/etc/taos/taos.cfg")], &["serverPort"]),
    ]
}

/// 从配置文件文本里按 key 提取端口（兼容 `port = 3306` / `port 6379` / `port: 27017` / XML 标签）。
pub fn parse_config_port(text: &str, keys: &[&str]) -> Option<u16> {
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        for key in keys {
            // XML: <http_port>8123</http_port>（可与父标签同行）
            let tag = format!("<{key}>");
            if let Some(pos) = t.find(&tag) {
                let rest = &t[pos + tag.len()..];
                if let Some(end) = rest.find('<') {
                    if let Ok(v) = rest[..end].trim().parse::<u16>() {
                        return Some(v);
                    }
                }
            }
            if let Some(rest) = t.strip_prefix(key) {
                if rest.starts_with(['=', ':', ' ', '\t']) {
                    let num: String = rest
                        .trim_start_matches(['=', ':', ' ', '\t'])
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Ok(v) = num.parse::<u16>() {
                        if v > 0 {
                            return Some(v);
                        }
                    }
                }
            }
        }
    }
    None
}

pub(crate) struct ConfigHit {
    pub(crate) kind: &'static str,
    pub(crate) display: &'static str,
    pub(crate) path: PathBuf,
    pub(crate) port: Option<u16>,
}

pub(crate) fn scan_configs() -> Vec<ConfigHit> {
    let mut out = Vec::new();
    for (kind, display, paths, keys) in config_candidates() {
        for path in paths {
            if path.exists() {
                let port = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| parse_config_port(&text, keys));
                out.push(ConfigHit { kind, display, path, port });
                break;
            }
        }
    }
    out
}

