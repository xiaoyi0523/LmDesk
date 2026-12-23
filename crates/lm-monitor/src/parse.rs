//! 纯解析器：ss / lsof / netstat / nvidia-smi / smartctl JSON / lsof -F。
//! 本机与远程（lm-ssh）共用同一套解析，输出统一结构。

use crate::model::*;

/// 拆 "addr:port" / "[::1]:22" / "*:22" / "127.0.0.1.22"（mac netstat 点分）。
pub fn split_addr_port(s: &str) -> (String, Option<u16>) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((addr, port)) = rest.split_once("]:") {
            return (addr.to_string(), port.parse().ok());
        }
        return (s.to_string(), None);
    }
    if let Some((addr, port)) = s.rsplit_once(':') {
        if let Ok(p) = port.parse::<u16>() {
            // 裸 IPv6 无端口时 rsplit 会误拆：ss/lsof 输出裸 IPv6 必带 []，
            // 但 Linux netstat 是 `:::8080` / `fe80::1:22` 这种裸拼端口形态。
            // 连接列表里地址后必跟端口（或 :*），故 addr 含 `::` 压缩段时
            // 也接受拆分；无压缩段的多冒号地址不拆，避免误拆纯 IPv6。
            if !addr.contains(':') || addr.contains("::") {
                return (addr.to_string(), Some(p));
            }
        }
        if port == "*" {
            return (addr.to_string(), None);
        }
    }
    if let Some((addr, port)) = s.rsplit_once('.') {
        if let Ok(p) = port.parse::<u16>() {
            return (addr.to_string(), Some(p));
        }
    }
    (s.to_string(), None)
}

/// 连接状态统一口径（MON-01）：各采集命令写法不一——ss 用缩写
/// ESTAB、Windows netstat 用 LISTENING、lsof 用 ESTABLISHED/LISTEN。
/// 不归一前端按 LISTEN/ESTABLISHED 计数会整类漏数，故在此收敛。
fn norm_state(s: &str) -> String {
    let state = s.trim().to_ascii_uppercase().replace('-', "_");
    match state.as_str() {
        "ESTAB" => "ESTABLISHED".to_string(),
        "LISTENING" => "LISTEN".to_string(),
        "SYN_RECV" => "SYN_RECEIVED".to_string(),
        _ => state,
    }
}

/// 解析 `ss -tunap`（Linux）。进程列形如 users:(("sshd",pid=123,fd=3))，
/// 无权限时进程列缺失，pid/进程名为 None（不假装）。
pub fn parse_ss(output: &str) -> Vec<ConnectionInfo> {
    let mut out = Vec::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || cols[0] == "Netid" {
            continue;
        }
        let proto = cols[0].to_ascii_lowercase();
        if !matches!(proto.as_str(), "tcp" | "udp" | "tcp6" | "udp6" | "raw" | "icmp") {
            continue;
        }
        let (local_addr, local_port) = split_addr_port(cols[4]);
        let (remote_addr, remote_port) = if cols.len() >= 6 {
            let (a, p) = split_addr_port(cols[5]);
            (Some(a), p)
        } else {
            (None, None)
        };
        let mut pid = None;
        let mut process_name = None;
        if cols.len() >= 7 {
            let proc_col = cols[6..].join(" ");
            if let Some(start) = proc_col.find("((\"") {
                let rest = &proc_col[start + 3..];
                if let Some(end) = rest.find('"') {
                    process_name = Some(rest[..end].to_string());
                }
            }
            if let Some(pos) = proc_col.find("pid=") {
                let digits: String = proc_col[pos + 4..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                pid = digits.parse().ok();
            }
        }
        out.push(ConnectionInfo {
            protocol: proto,
            local_addr,
            local_port: local_port.unwrap_or(0),
            remote_addr,
            // 0.0.0.0:0 / [::]:0 的 0 不是真端口，记 None
            remote_port: remote_port.filter(|p| *p != 0),
            state: norm_state(cols[1]),
            pid,
            process_name,
        });
    }
    out
}

/// 解析 `lsof -nP -iTCP -iUDP`（macOS/Linux）。
/// NAME 列形如 `*:22 (LISTEN)`、`1.2.3.4:22->5.6.7.8:123 (ESTABLISHED)`、`*:53`。
pub fn parse_lsof_connections(output: &str) -> Vec<ConnectionInfo> {
    let mut out = Vec::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 || cols[0] == "COMMAND" {
            continue;
        }
        let pid: Option<u32> = cols[1].parse().ok();
        // TYPE 列 IPv4/IPv6，NODE 列 TCP/UDP
        let node = cols[7].to_ascii_lowercase();
        if node != "tcp" && node != "udp" {
            continue;
        }
        let proto = if cols[4].eq_ignore_ascii_case("ipv6") {
            format!("{node}6")
        } else {
            node
        };
        let name = cols[8];
        let state = if cols.len() >= 10 {
            norm_state(cols[9].trim_matches(|c| c == '(' || c == ')'))
        } else if proto.starts_with("udp") {
            "UNCONN".to_string()
        } else {
            String::new()
        };
        let (local, remote) = match name.split_once("->") {
            Some((l, r)) => (l, Some(r)),
            None => (name, None),
        };
        let (local_addr, local_port) = split_addr_port(local);
        let (remote_addr, remote_port) = match remote {
            Some(r) => {
                let (a, p) = split_addr_port(r);
                (Some(a), p)
            }
            None => (None, None),
        };
        out.push(ConnectionInfo {
            protocol: proto,
            local_addr,
            local_port: local_port.unwrap_or(0),
            remote_addr,
            // 0.0.0.0:0 / [::]:0 的 0 不是真端口，记 None
            remote_port: remote_port.filter(|p| *p != 0),
            state,
            pid,
            process_name: Some(cols[0].to_string()),
        });
    }
    out
}

/// 解析 netstat：Windows `netstat -ano` 与 Linux `netstat -tunap` 两种形态。
pub fn parse_netstat(output: &str) -> Vec<ConnectionInfo> {
    let mut out = Vec::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let proto = cols[0].to_ascii_lowercase();
        if !matches!(proto.as_str(), "tcp" | "udp" | "tcp6" | "udp6") {
            continue;
        }
        // Windows: TCP local foreign state pid / UDP local *:* pid
        // Linux:   tcp recv send local foreign state pid/program
        let is_linux = cols[1].chars().all(|c| c.is_ascii_digit())
            && cols[2].chars().all(|c| c.is_ascii_digit())
            && cols.len() >= 6;
        let (local_s, remote_s, state, pid, process_name) = if is_linux {
            // Linux UDP 行没有状态列：udp recv send local foreign pid/program
            //（无 -p 权限时最后一列是 `-`）；按 TCP 形态读会把 pid/program
            // 当状态、进程全丢（MON-01）。
            let (state, proc_col) = if proto.starts_with("udp") && cols.len() == 6 {
                ("UNCONN".to_string(), cols.get(5))
            } else {
                (norm_state(cols[5]), cols.get(6))
            };
            let (pid, name) = match proc_col.and_then(|s| s.split_once('/')) {
                Some((p, n)) => (p.parse().ok(), Some(n.to_string())),
                None => (proc_col.and_then(|s| s.parse().ok()), None),
            };
            (cols[3], cols[4], state, pid, name)
        } else if proto.starts_with("udp") {
            (cols[1], cols[2], "UNCONN".to_string(), cols.get(3).and_then(|s| s.parse().ok()), None)
        } else {
            (
                cols[1],
                cols[2],
                cols.get(3).map(|s| norm_state(s)).unwrap_or_default(),
                cols.get(4).and_then(|s| s.parse().ok()),
                None,
            )
        };
        let (local_addr, local_port) = split_addr_port(local_s);
        let (remote_addr, remote_port) = {
            let (a, p) = split_addr_port(remote_s);
            (Some(a), p)
        };
        out.push(ConnectionInfo {
            protocol: proto,
            local_addr,
            local_port: local_port.unwrap_or(0),
            remote_addr,
            // 0.0.0.0:0 / [::]:0 的 0 不是真端口，记 None
            remote_port: remote_port.filter(|p| *p != 0),
            state,
            pid,
            process_name,
        });
    }
    out
}

/// 解析 `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits`
/// 显存单位 MiB、功耗 W；`[N/A]` 记 None。
pub fn parse_nvidia_smi(output: &str) -> Vec<GpuInfo> {
    let num = |s: &str| -> Option<f64> { s.trim().parse::<f64>().ok() };
    output
        .lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').map(|c| c.trim()).collect();
            if cols.len() < 6 || cols[0].is_empty() {
                return None;
            }
            Some(GpuInfo {
                name: cols[0].to_string(),
                vendor: "NVIDIA".into(),
                usage_percent: num(cols[1]),
                memory_used_bytes: num(cols[2]).map(|m| (m * 1024.0 * 1024.0) as u64),
                memory_total_bytes: num(cols[3]).map(|m| (m * 1024.0 * 1024.0) as u64),
                temperature_celsius: num(cols[4]),
                power_watts: num(cols[5]),
                source: "nvidia-smi".into(),
            })
        })
        .collect()
}

/// 解析 `smartctl -H -A -i -j <device>` 的 JSON（ATA 与 NVMe 两种形态）。
pub fn parse_smartctl_json(device: &str, json_text: &str) -> Option<SmartInfo> {
    let v: serde_json::Value = serde_json::from_str(json_text).ok()?;
    let mut info = SmartInfo {
        device: v
            .pointer("/device/name")
            .and_then(|x| x.as_str())
            .unwrap_or(device)
            .to_string(),
        model: v.get("model_name").and_then(|x| x.as_str()).map(str::to_string),
        serial: v.get("serial_number").and_then(|x| x.as_str()).map(str::to_string),
        healthy: v.pointer("/smart_status/passed").and_then(|x| x.as_bool()),
        temperature_celsius: v
            .pointer("/temperature/current")
            .and_then(|x| x.as_f64()),
        power_on_hours: v.pointer("/power_on_time/hours").and_then(|x| x.as_u64()),
        ..Default::default()
    };
    if let Some(nvme) = v.get("nvme_smart_health_information_log") {
        info.percentage_used = nvme.get("percentage_used").and_then(|x| x.as_u64());
        info.available_spare_percent =
            nvme.get("available_spare").and_then(|x| x.as_u64());
        info.media_errors = nvme.get("media_errors").and_then(|x| x.as_u64());
        if info.temperature_celsius.is_none() {
            info.temperature_celsius = nvme.get("temperature").and_then(|x| x.as_f64());
        }
        if info.power_on_hours.is_none() {
            info.power_on_hours = nvme.get("power_on_hours").and_then(|x| x.as_u64());
        }
    }
    if let Some(table) = v
        .pointer("/ata_smart_attributes/table")
        .and_then(|x| x.as_array())
    {
        for attr in table {
            let raw = attr.pointer("/raw/value").and_then(|x| x.as_u64());
            match attr.get("id").and_then(|x| x.as_u64()) {
                Some(5) => info.reallocated_sectors = raw,
                Some(187) => info.reported_uncorrectable = raw,
                Some(197) => info.pending_sectors = raw,
                Some(198) => info.offline_uncorrectable = raw,
                _ => {}
            }
        }
    }
    Some(info)
}

/// 解析 `smartctl --scan -j` 的设备列表（name, type）。
pub fn parse_smartctl_scan(json_text: &str) -> Vec<(String, Option<String>)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_text) else {
        return Vec::new();
    };
    v.get("devices")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|d| {
                    let name = d.get("name")?.as_str()?.to_string();
                    let ty = d.get("type").and_then(|x| x.as_str()).map(str::to_string);
                    Some((name, ty))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 解析 `lsof -F pcnafu -- <path>` 字段输出（p=pid c=命令 n=文件名
/// a=访问模式 f=fd u=uid）。同一进程多 fd 合并为一条（保留首个 fd）。
pub fn parse_lsof_holders(output: &str) -> Vec<FileHolder> {
    let mut out: Vec<FileHolder> = Vec::new();
    let mut cur: Option<FileHolder> = None;
    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let (tag, value) = line.split_at(1);
        match tag {
            "p" => {
                if let Some(h) = cur.take() {
                    out.push(h);
                }
                cur = Some(FileHolder {
                    pid: value.trim().parse().unwrap_or(0),
                    ..Default::default()
                });
            }
            "c" => {
                if let Some(h) = &mut cur {
                    h.process_name = value.to_string();
                }
            }
            "u" => {
                if let Some(h) = &mut cur {
                    h.user = Some(value.to_string());
                }
            }
            "f" => {
                if let Some(h) = &mut cur {
                    if h.fd.is_none() {
                        h.fd = Some(value.to_string());
                    }
                }
            }
            "a" => {
                if let Some(h) = &mut cur {
                    if h.access.is_none() {
                        h.access = Some(value.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(h) = cur.take() {
        out.push(h);
    }
    out.retain(|h| h.pid != 0);
    out
}

/// 解析远程 `fuser <path>` 输出（形如 `/path: 1234 5678c`），只有 pid。
pub fn parse_fuser(output: &str) -> Vec<FileHolder> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Some((_, rest)) = line.split_once(':') else { continue };
        for tok in rest.split_whitespace() {
            let digits: String = tok.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(pid) = digits.parse::<u32>() {
                if pid != 0 && !out.iter().any(|h: &FileHolder| h.pid == pid) {
                    out.push(FileHolder { pid, ..Default::default() });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addr_port_variants() {
        assert_eq!(split_addr_port("127.0.0.1:22"), ("127.0.0.1".into(), Some(22)));
        assert_eq!(split_addr_port("[::1]:8080"), ("::1".into(), Some(8080)));
        assert_eq!(split_addr_port("*:53"), ("*".into(), Some(53)));
        assert_eq!(split_addr_port("127.0.0.1.22"), ("127.0.0.1".into(), Some(22)));
        assert_eq!(split_addr_port("*:*"), ("*".into(), None));
        // Linux netstat 裸 IPv6 拼端口（MON-01：此前拆不出端口记 0）
        assert_eq!(split_addr_port(":::8080"), ("::".into(), Some(8080)));
        assert_eq!(split_addr_port("fe80::1:22"), ("fe80::1".into(), Some(22)));
        assert_eq!(split_addr_port(":::*"), ("::".into(), None));
    }

    #[test]
    fn ss_with_and_without_process() {
        let out = "Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n\
tcp LISTEN 0 4096 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=123,fd=3))\n\
tcp ESTAB 0 0 10.0.0.2:22 10.0.0.9:51234 users:((\"sshd\",pid=456,fd=4))\n\
udp UNCONN 0 0 [::]:53 [::]:*\n";
        let conns = parse_ss(out);
        assert_eq!(conns.len(), 3);
        assert_eq!(conns[0].local_port, 22);
        assert_eq!(conns[0].pid, Some(123));
        assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
        // ss 缩写 ESTAB 归一为 ESTABLISHED（MON-01）
        assert_eq!(conns[1].state, "ESTABLISHED");
        assert_eq!(conns[1].remote_port, Some(51234));
        assert_eq!(conns[2].pid, None);
        assert_eq!(conns[2].local_addr, "::");
    }

    #[test]
    fn lsof_connections_macos_shape() {
        let out = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n\
sshd 123 root 3u IPv4 0x1 0t0 TCP *:22 (LISTEN)\n\
curl 999 app 5u IPv4 0x2 0t0 TCP 10.0.0.2:51234->93.184.216.34:443 (ESTABLISHED)\n\
mDNSResponder 88 _mdns 7u IPv6 0x3 0t0 UDP *:5353\n";
        let conns = parse_lsof_connections(out);
        assert_eq!(conns.len(), 3);
        assert_eq!(conns[0].state, "LISTEN");
        assert_eq!(conns[1].remote_port, Some(443));
        assert_eq!(conns[1].process_name.as_deref(), Some("curl"));
        assert_eq!(conns[2].protocol, "udp6");
        assert_eq!(conns[2].state, "UNCONN");
    }

    #[test]
    fn netstat_windows_and_linux() {
        let win = "Active Connections\n\n  Proto  Local Address          Foreign Address        State           PID\n\
  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1234\n\
  TCP    10.0.0.2:51234         93.184.216.34:443      ESTABLISHED     999\n\
  UDP    0.0.0.0:53             *:*                                    888\n";
        let conns = parse_netstat(win);
        assert_eq!(conns.len(), 3);
        assert_eq!(conns[0].pid, Some(1234));
        // Windows LISTENING 归一为 LISTEN（MON-01）；0.0.0.0:0 远程端口记 None
        assert_eq!(conns[0].state, "LISTEN");
        assert_eq!(conns[0].remote_port, None);
        assert_eq!(conns[2].state, "UNCONN");
        assert_eq!(conns[2].pid, Some(888));

        let linux = "tcp 0 0 0.0.0.0:22 0.0.0.0:* LISTEN 123/sshd\n\
tcp6 0 0 :::8080 :::* LISTEN 456/node\n\
udp6 0 0 fe80::1:53 :::* 789/dnsmasq\n\
udp 0 0 0.0.0.0:68 0.0.0.0:* -\n";
        let conns = parse_netstat(linux);
        assert_eq!(conns.len(), 4);
        assert_eq!(conns[0].process_name.as_deref(), Some("sshd"));
        assert_eq!(conns[1].protocol, "tcp6");
        assert_eq!(conns[1].local_addr, "::");
        assert_eq!(conns[1].local_port, 8080);
        // Linux UDP 无状态列：状态记 UNCONN，pid/进程不丢
        assert_eq!(conns[2].local_addr, "fe80::1");
        assert_eq!(conns[2].local_port, 53);
        assert_eq!(conns[2].state, "UNCONN");
        assert_eq!(conns[2].pid, Some(789));
        assert_eq!(conns[2].process_name.as_deref(), Some("dnsmasq"));
        assert_eq!(conns[3].state, "UNCONN");
        assert_eq!(conns[3].pid, None);
    }

    #[test]
    fn nvidia_csv_with_na() {
        let out = "NVIDIA GeForce RTX 4070, 35, 2048, 12282, 55, 120.5\n\
NVIDIA T400, [N/A], 0, 4096, [N/A], [N/A]\n";
        let gpus = parse_nvidia_smi(out);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].usage_percent, Some(35.0));
        assert_eq!(gpus[0].memory_total_bytes, Some(12282 * 1024 * 1024));
        assert_eq!(gpus[1].usage_percent, None);
    }

    #[test]
    fn smartctl_ata_and_nvme() {
        let ata = r#"{"device":{"name":"/dev/sda"},"model_name":"WDC WD10","serial_number":"X1",
        "smart_status":{"passed":true},"temperature":{"current":38},"power_on_time":{"hours":12345},
        "ata_smart_attributes":{"table":[{"id":5,"raw":{"value":2}},{"id":197,"raw":{"value":1}}]}}"#;
        let info = parse_smartctl_json("/dev/sda", ata).unwrap();
        assert_eq!(info.healthy, Some(true));
        assert_eq!(info.reallocated_sectors, Some(2));
        assert_eq!(info.pending_sectors, Some(1));
        assert_eq!(info.power_on_hours, Some(12345));

        let nvme = r#"{"device":{"name":"/dev/nvme0"},"model_name":"Samsung 990",
        "smart_status":{"passed":true},
        "nvme_smart_health_information_log":{"temperature":41,"percentage_used":7,
        "available_spare":100,"media_errors":0,"power_on_hours":999}}"#;
        let info = parse_smartctl_json("/dev/nvme0", nvme).unwrap();
        assert_eq!(info.percentage_used, Some(7));
        assert_eq!(info.temperature_celsius, Some(41.0));

        let scan = r#"{"devices":[{"name":"/dev/sda","type":"sat"},{"name":"/dev/nvme0","type":"nvme"}]}"#;
        assert_eq!(parse_smartctl_scan(scan).len(), 2);
        assert!(parse_smartctl_json("/dev/x", "not json").is_none());
    }

    #[test]
    fn lsof_holders_and_fuser() {
        let out = "p123\ncsshd\nu0\nf3\na r\nn/etc/hosts\np999\ncnode\nu1000\nf12\naw\nn/var/log/app.log\n";
        // lsof -F 的 a 字段无空格，上面 "a r" 是容错样本
        let holders = parse_lsof_holders(out);
        assert_eq!(holders.len(), 2);
        assert_eq!(holders[0].process_name, "sshd");
        assert_eq!(holders[1].access.as_deref(), Some("w"));

        let holders = parse_fuser("/var/log/app.log: 1234 5678c 1234\n");
        assert_eq!(holders.len(), 2);
        assert_eq!(holders[1].pid, 5678);
    }
}
