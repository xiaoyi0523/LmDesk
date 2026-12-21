// ---------------------------------------------------------------------------
// 协议识别（纯函数，单测覆盖）
// ---------------------------------------------------------------------------

/// MySQL/MariaDB/Doris/StarRocks 握手包：4 字节包头 + protocol(1) + 版本串(NUL 结尾)。
/// 返回版本串。ERR 包（首字节 0xff）也算 MySQL 家族应答，版本未知返回空串标记。
pub fn parse_mysql_handshake(data: &[u8]) -> Option<String> {
    if data.len() < 6 {
        return None;
    }
    let payload = &data[4..];
    if payload[0] == 0xff {
        return Some(String::new()); // ERR 包：如 host 不允许连接，仍是 MySQL 家族
    }
    if payload[0] != 10 {
        return None; // protocol version 恒为 10
    }
    let end = payload[1..].iter().position(|&b| b == 0)? + 1;
    let ver = String::from_utf8_lossy(&payload[1..end]).trim().to_string();
    if ver.is_empty() || !ver.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(ver)
}

/// 由 MySQL 家族版本串细分展示名/种类（9030 端口 Doris/StarRocks 靠版本串区分）。
pub fn classify_mysql_family(version: &str, port: u16) -> (&'static str, &'static str) {
    let v = version.to_ascii_lowercase();
    if v.contains("mariadb") {
        ("mysql", "MariaDB")
    } else if v.contains("starrocks") {
        ("starrocks", "StarRocks")
    } else if v.contains("doris") {
        ("doris", "Doris")
    } else if port == 9030 {
        ("doris", "Doris / StarRocks")
    } else {
        ("mysql", "MySQL")
    }
}

/// Redis INFO 输出取 redis_version。
pub fn parse_redis_info(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("redis_version:"))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// SSH banner：SSH-2.0-OpenSSH_9.6 → 版本部分。
pub fn parse_ssh_banner(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    line.strip_prefix("SSH-").map(|rest| rest.to_string())
}

/// FTP banner：220 (vsFTPd 3.0.5) / 220 ProFTPD ...。
pub fn parse_ftp_banner(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    if line.starts_with("220") {
        Some(line.trim_start_matches("220").trim().trim_matches(|c| c == '(' || c == ')').to_string())
    } else {
        None
    }
}

/// HTTP 响应体 JSON 里取版本：ES version.number / Docker Version。
pub fn parse_http_version(kind: &str, body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    match kind {
        "elasticsearch" => v
            .get("version")
            .and_then(|x| x.get("number"))
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        "docker" => v.get("Version").and_then(|x| x.as_str()).map(|s| s.to_string()),
        _ => None,
    }
}

/// SQLServer TDS PreLogin 应答：包类型 0x04，选项表里 VERSION(0x00) 指向
/// major.minor.build(2 字节大端)…。返回 "16.0.1000" 形式。
pub fn parse_tds_prelogin(data: &[u8]) -> Option<String> {
    if data.len() < 9 || data[0] != 0x04 {
        return None;
    }
    let payload = &data[8..];
    let mut i = 0;
    while i + 5 <= payload.len() {
        let token = payload[i];
        if token == 0xff {
            break;
        }
        let offset = u16::from_be_bytes([payload[i + 1], payload[i + 2]]) as usize;
        let len = u16::from_be_bytes([payload[i + 3], payload[i + 4]]) as usize;
        if token == 0x00 && len >= 4 && offset + 4 <= payload.len() {
            let d = &payload[offset..offset + 4];
            let build = u16::from_be_bytes([d[2], d[3]]);
            return Some(format!("{}.{}.{}", d[0], d[1], build));
        }
        i += 5;
    }
    None
}

/// Cassandra native protocol 应答帧：version(0x84/0x85) flags stream opcode。
/// SUPPORTED=0x06 / ERROR=0x00 都算 Cassandra 应答。
pub fn is_cassandra_frame(data: &[u8]) -> bool {
    data.len() >= 9 && (data[0] == 0x84 || data[0] == 0x85) && matches!(data[4], 0x00 | 0x06)
}

/// MongoDB OP_MSG 应答里粗提取 buildInfo 的 version 字符串（BSON string 元素）。
pub fn parse_mongo_version(data: &[u8]) -> Option<String> {
    // BSON: 0x02 "version\0" int32 len "x.y.z\0"
    let needle = b"\x02version\x00";
    let pos = data.windows(needle.len()).position(|w| w == needle)? + needle.len();
    if pos + 4 > data.len() {
        return None;
    }
    let len = i32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
    if len == 0 || pos + 4 + len > data.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&data[pos + 4..pos + 4 + len - 1]).trim().to_string();
    if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        Some(s)
    } else {
        None
    }
}

/// 是否 MongoDB OP_MSG 应答（opcode 2013 小端）。
pub fn is_mongo_opmsg(data: &[u8]) -> bool {
    data.len() >= 16 && i32::from_le_bytes([data[12], data[13], data[14], data[15]]) == 2013
}

