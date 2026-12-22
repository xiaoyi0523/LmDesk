use super::*;

// ---------------------------------------------------------------------------
// 端口探测
// ---------------------------------------------------------------------------

pub(crate) async fn read_some(stream: &mut TcpStream, buf: &mut [u8]) -> usize {
    match tokio::time::timeout(IO_TIMEOUT, stream.read(buf)).await {
        Ok(Ok(n)) => n,
        _ => 0,
    }
}

pub(crate) async fn http_get(stream: &mut TcpStream, path: &str) -> String {
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUser-Agent: LmDesk-Scan\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).await.is_err() {
        return String::new();
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = read_some(stream, &mut buf).await;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() > 64 * 1024 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&out).to_string();
    match text.split_once("\r\n\r\n") {
        Some((_, body)) => body.to_string(),
        None => text,
    }
}

/// 探测单个端口；连不上返回 None，连上按协议识别填充。
pub(crate) async fn probe_port(kind: &'static str, display: &'static str, port: u16) -> Option<LocalService> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .ok()?
        .ok()?;
    let mut svc = LocalService::new(kind, display);
    svc.port = Some(port);
    svc.status = "running".into();
    svc.confidence = "probable".into();
    svc.add_source("端口探测");
    svc.detail = Some(format!("127.0.0.1:{port} 端口开放"));
    let mut buf = [0u8; 8192];

    match kind {
        "mysql" | "doris" => {
            let n = read_some(&mut stream, &mut buf).await;
            if let Some(ver) = parse_mysql_handshake(&buf[..n]) {
                let (k, name) = classify_mysql_family(&ver, port);
                svc.kind = k.into();
                svc.display_name = name.into();
                svc.default_username = default_username(k).map(|s| s.to_string());
                svc.confidence = "confirmed".into();
                if !ver.is_empty() {
                    svc.version = Some(ver.clone());
                    svc.detail = Some(format!("MySQL 协议握手，版本 {ver}"));
                } else {
                    svc.detail = Some("MySQL 协议应答（ERR 包，版本未知）".into());
                }
                if port == 9030 && name == "Doris / StarRocks" {
                    svc.detail = Some("9030 为 Doris/StarRocks FE 端口，版本串未区分，导入后可在编辑中改类型".into());
                }
            }
        }
        "postgres" => {
            // SSLRequest: len=8, code=80877103；应答单字节 S/N
            let _ = stream.write_all(&[0, 0, 0, 8, 4, 210, 22, 47]).await;
            let n = read_some(&mut stream, &mut buf).await;
            if n >= 1 && (buf[0] == b'S' || buf[0] == b'N') {
                svc.confidence = "confirmed".into();
                svc.detail = Some(format!(
                    "PostgreSQL 协议应答（SSL {}）",
                    if buf[0] == b'S' { "支持" } else { "不支持" }
                ));
            }
        }
        "redis" => {
            let _ = stream.write_all(b"PING\r\n").await;
            let n = read_some(&mut stream, &mut buf).await;
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            if text.starts_with("+PONG") || text.contains("NOAUTH") || text.starts_with("-ERR") {
                svc.confidence = "confirmed".into();
                svc.detail = Some(if text.contains("NOAUTH") {
                    "Redis 应答，需要密码认证".into()
                } else {
                    "Redis PING 应答 PONG".into()
                });
                // 再试 INFO 拿版本（需认证时会失败，忽略）
                let _ = stream.write_all(b"INFO server\r\n").await;
                let n2 = read_some(&mut stream, &mut buf).await;
                if let Some(v) = parse_redis_info(&String::from_utf8_lossy(&buf[..n2])) {
                    svc.version = Some(v);
                }
            }
        }
        "mongo" => {
            // OP_MSG {buildInfo: 1}
            let doc: &[u8] = b"\x13\x00\x00\x00\x10buildInfo\x00\x01\x00\x00\x00\x00";
            let total = 16 + 4 + 1 + doc.len();
            let mut pkt = Vec::with_capacity(total);
            pkt.extend_from_slice(&(total as i32).to_le_bytes());
            pkt.extend_from_slice(&1i32.to_le_bytes());
            pkt.extend_from_slice(&0i32.to_le_bytes());
            pkt.extend_from_slice(&2013i32.to_le_bytes());
            pkt.extend_from_slice(&0i32.to_le_bytes()); // flagBits
            pkt.push(0); // section kind: body
            pkt.extend_from_slice(doc);
            let _ = stream.write_all(&pkt).await;
            let n = read_some(&mut stream, &mut buf).await;
            if is_mongo_opmsg(&buf[..n]) {
                svc.confidence = "confirmed".into();
                svc.version = parse_mongo_version(&buf[..n]);
                svc.detail = Some("MongoDB OP_MSG 应答".into());
            }
        }
        "sql_server" => {
            // TDS PreLogin 包
            let pkt: [u8; 32] = [
                0x12, 0x01, 0x00, 0x20, 0x00, 0x00, 0x01, 0x00, // 包头 type=0x12 len=32
                0x00, 0x00, 0x0b, 0x00, 0x06, // VERSION offset=11（相对 PreLogin 数据）len=6
                0x01, 0x00, 0x11, 0x00, 0x01, // ENCRYPTION offset=17 len=1
                0xff, // terminator
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // version 数据
                0x02, // encryption: NOT_SUP
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ];
            let _ = stream.write_all(&pkt).await;
            let n = read_some(&mut stream, &mut buf).await;
            if n >= 1 && buf[0] == 0x04 {
                svc.confidence = "confirmed".into();
                svc.version = parse_tds_prelogin(&buf[..n]);
                svc.detail = Some("SQLServer TDS PreLogin 应答".into());
            }
        }
        "clickhouse" if port == 8123 => {
            let body = http_get(&mut stream, "/ping").await;
            if body.trim().starts_with("Ok") {
                svc.confidence = "confirmed".into();
                svc.detail = Some("ClickHouse HTTP /ping 应答 Ok".into());
                // 试 SELECT version()（可能需认证）
                if let Ok(mut s2) = TcpStream::connect(&addr).await {
                    let v = http_get(&mut s2, "/?query=SELECT%20version()").await;
                    let v = v.trim().to_string();
                    if v.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        svc.version = Some(v);
                    }
                }
            }
        }
        "elasticsearch" => {
            let body = http_get(&mut stream, "/").await;
            if body.contains("tagline") || body.contains("\"cluster_name\"") {
                svc.confidence = "confirmed".into();
                svc.version = parse_http_version("elasticsearch", &body);
                svc.detail = Some("Elasticsearch HTTP 应答".into());
            }
        }
        "cassandra" => {
            // OPTIONS 帧：version=0x04 flags=0 stream=0 opcode=0x05 len=0
            let _ = stream.write_all(&[0x04, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00]).await;
            let n = read_some(&mut stream, &mut buf).await;
            if is_cassandra_frame(&buf[..n]) {
                svc.confidence = "confirmed".into();
                svc.detail = Some("Cassandra native protocol 应答".into());
            }
        }
        "docker" if port == 2375 => {
            let body = http_get(&mut stream, "/version").await;
            if body.contains("ApiVersion") || body.contains("\"Version\"") {
                svc.confidence = "confirmed".into();
                svc.version = parse_http_version("docker", &body);
                svc.detail = Some("Docker TCP API 应答".into());
            }
        }
        "ssh" => {
            let n = read_some(&mut stream, &mut buf).await;
            if let Some(v) = parse_ssh_banner(&String::from_utf8_lossy(&buf[..n])) {
                svc.confidence = "confirmed".into();
                svc.version = Some(v.clone());
                svc.detail = Some(format!("SSH banner：SSH-{v}"));
            }
        }
        "ftp" => {
            let n = read_some(&mut stream, &mut buf).await;
            if let Some(v) = parse_ftp_banner(&String::from_utf8_lossy(&buf[..n])) {
                svc.confidence = "confirmed".into();
                if !v.is_empty() {
                    svc.version = Some(v.clone());
                    svc.detail = Some(format!("FTP banner：220 {v}"));
                }
            }
        }
        "tdengine" if port == 6041 => {
            let body = http_get(&mut stream, "/rest/sql").await;
            if body.contains("code") || body.contains("desc") {
                svc.confidence = "confirmed".into();
                svc.detail = Some("TDengine REST 接口应答（导入端口为 6041）".into());
            }
        }
        _ => {}
    }
    Some(svc)
}

/// Docker 本地 socket 探测（unix socket 发 HTTP /version）。
pub(crate) async fn probe_docker_sockets() -> Vec<LocalService> {
    let mut out = Vec::new();
    #[cfg(unix)]
    {
        let home = crate::settings_backend::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        let candidates = [
            "/var/run/docker.sock".to_string(),
            "/run/docker.sock".to_string(),
            format!("{home}/.docker/run/docker.sock"),
            format!("{home}/.colima/default/docker.sock"),
            format!("{home}/.rd/docker.sock"),
        ];
        for path in candidates {
            if !Path::new(&path).exists() {
                continue;
            }
            let mut svc = LocalService::new("docker", "Docker");
            svc.host = path.clone();
            svc.port = None;
            svc.status = "running".into();
            svc.confidence = "probable".into();
            svc.add_source("Docker Socket");
            svc.detail = Some(format!("本地 socket {path}"));
            if let Ok(mut s) = tokio::net::UnixStream::connect(&path).await {
                let req = "GET /version HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
                if s.write_all(req.as_bytes()).await.is_ok() {
                    let mut buf = [0u8; 8192];
                    let n = match tokio::time::timeout(IO_TIMEOUT, s.read(&mut buf)).await {
                        Ok(Ok(n)) => n,
                        _ => 0,
                    };
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some((_, body)) = text.split_once("\r\n\r\n") {
                        if body.contains("ApiVersion") {
                            svc.confidence = "confirmed".into();
                            svc.version = parse_http_version("docker", body);
                            svc.detail = Some(format!("Docker socket {path}，API 应答"));
                        }
                    }
                }
            }
            out.push(svc);
            break; // 一个可用 socket 足够
        }
    }
    #[cfg(windows)]
    {
        // 命名管道真连通（审计四-29）：连管道发 HTTP /version 区分三态——
        // API 应答=运行中已确认；管道在但无应答=已安装未启动/引擎未就绪；
        // 管道不在但 Docker Desktop 已装=已安装未启动；都没装不报。
        let pipe = r"\\.\pipe\docker_engine";
        let desktop_installed = [
            r"C:\Program Files\Docker\Docker\Docker Desktop.exe",
            r"C:\Program Files\Docker\Docker\resources\com.docker.backend.exe",
        ]
        .iter()
        .any(|p| Path::new(p).exists());
        if Path::new(pipe).exists() {
            let mut svc = LocalService::new("docker", "Docker");
            svc.host = pipe.to_string();
            svc.add_source("Docker Socket");
            let mut answered = false;
            if let Ok(mut client) =
                tokio::net::windows::named_pipe::ClientOptions::new().open(pipe)
            {
                let req = "GET /version HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
                if client.write_all(req.as_bytes()).await.is_ok() {
                    let mut buf = [0u8; 8192];
                    let n = match tokio::time::timeout(IO_TIMEOUT, client.read(&mut buf)).await {
                        Ok(Ok(n)) => n,
                        _ => 0,
                    };
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some((_, body)) = text.split_once("\r\n\r\n") {
                        if body.contains("ApiVersion") {
                            answered = true;
                            svc.version = parse_http_version("docker", body);
                        }
                    }
                }
            }
            if answered {
                svc.status = "running".into();
                svc.confidence = "confirmed".into();
                svc.detail = Some(format!("Docker 命名管道 {pipe}，API 应答"));
            } else {
                svc.status = "installed".into();
                svc.confidence = "probable".into();
                svc.detail = Some(format!(
                    "Docker 命名管道 {pipe} 存在但 API 无应答（引擎未启动或未就绪）"
                ));
            }
            out.push(svc);
        } else if desktop_installed {
            let mut svc = LocalService::new("docker", "Docker");
            svc.host = pipe.to_string();
            svc.status = "installed".into();
            svc.confidence = "installed".into();
            svc.add_source("Docker Socket");
            svc.detail = Some("Docker Desktop 已安装但未启动（命名管道不存在）".into());
            out.push(svc);
        }
    }
    out
}

