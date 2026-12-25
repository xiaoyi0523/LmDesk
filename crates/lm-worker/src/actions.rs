//! C 档无密钥动作真实实现（std 网络 + 本地文件，不依赖连接凭证）：
//! url / port_probe / dns / cert_check（降级标注）/ disk_analysis /
//! health / notify webhook / backup_files（幂等复制 + sha256 清单）。
//! 非 C 档动作如实记 skipped——执行引擎抽取前 Worker 不假装能跑。

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lm_core::automation_backup::stream_file_digest;
use lm_core::worker_unattended::{is_secretless_action, RecapStatus};
use serde_json::{json, Value};

use crate::store::{append_jsonl, now_ms, Paths};

pub struct StepOutcome {
    pub status: RecapStatus,
    pub message: String,
    pub detail: Value,
}

fn ok(message: String, detail: Value) -> StepOutcome {
    StepOutcome { status: RecapStatus::Ok, message, detail }
}
fn changed(message: String, detail: Value) -> StepOutcome {
    StepOutcome { status: RecapStatus::Changed, message, detail }
}
fn failed(message: String, detail: Value) -> StepOutcome {
    StepOutcome { status: RecapStatus::Failed, message, detail }
}
fn skipped(message: String) -> StepOutcome {
    StepOutcome { status: RecapStatus::Skipped, message, detail: json!({}) }
}

fn cfg_str<'a>(cfg: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| cfg.get(k).and_then(Value::as_str)).filter(|s| !s.trim().is_empty())
}
fn cfg_u64(cfg: &Value, keys: &[&str], default: u64) -> u64 {
    keys.iter().find_map(|k| cfg.get(k).and_then(Value::as_u64)).unwrap_or(default)
}
fn timeout(cfg: &Value, default_secs: u64) -> Duration {
    Duration::from_secs(cfg_u64(cfg, &["timeout_secs"], default_secs).clamp(1, 120))
}

pub fn execute_step(paths: &Paths, task_id: &str, action: &str, cfg: &Value) -> StepOutcome {
    if !is_secretless_action(action) {
        // B 档：授权只把凭证子集加密保管，Worker 执行引擎尚未
        // 接入凭证动作，明说暂不执行，不假装跑过。
        return StepOutcome { status: RecapStatus::Skipped,
            message: format!(
                "需凭证动作 {action} 暂不执行：B 档授权仅保管凭证子集，Worker 尚未接入凭证执行引擎"),
            detail: json!({"needs_credential": true, "action": action}) };
    }
    match action {
        "url" => act_url(cfg),
        "port_probe" => act_port_probe(cfg),
        "dns" => act_dns(cfg),
        "cert_check" => act_cert_check(cfg),
        "disk_analysis" => act_disk_analysis(cfg),
        "health" | "check" => act_health(cfg),
        "notify" | "remind" => act_notify(paths, task_id, cfg),
        "backup_files" => act_backup_files(cfg),
        "condition" => act_condition(cfg),
        _ => skipped(format!("动作 {action} 未实现")),
    }
}

// ---------------------------------------------------------------------------
// 网络小工具（std TcpStream）
// ---------------------------------------------------------------------------

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let raw = raw.trim();
    let (https, rest) = if let Some(r) = raw.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        (false, r)
    } else if raw.contains("://") {
        return Err(format!("不支持的 URL 协议：{raw}"));
    } else {
        (false, raw)
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 字面量 [::1]:8080
        match stripped.split_once(']') {
            Some((h, rest)) => (h.to_string(),
                rest.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(if https { 443 } else { 80 })),
            None => return Err(format!("URL 主机不合法：{raw}")),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
                (h.to_string(), p.parse().map_err(|_| format!("URL 端口不合法：{raw}"))?)
            }
            _ => (authority.to_string(), if https { 443 } else { 80 }),
        }
    };
    if host.is_empty() { return Err(format!("URL 缺主机：{raw}")); }
    Ok(ParsedUrl { https, host, port, path: path.to_string() })
}

fn tcp_connect(host: &str, port: u16, dur: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (host, port).to_socket_addrs()
        .map_err(|e| format!("解析 {host} 失败：{e}"))?.collect();
    if addrs.is_empty() { return Err(format!("解析 {host} 无结果")); }
    let mut last = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, dur) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(dur));
                let _ = s.set_write_timeout(Some(dur));
                return Ok(s);
            }
            Err(e) => last = format!("连接 {addr} 失败：{e}"),
        }
    }
    Err(last)
}

/// 明文 HTTP 请求，返回状态码。https 不在此处理（调用方降级标注）。
fn http_request(url: &ParsedUrl, method: &str, body: Option<&str>, dur: Duration)
    -> Result<u16, String>
{
    let mut stream = tcp_connect(&url.host, url.port, dur)?;
    let host_header = if url.port == 80 { url.host.clone() } else { format!("{}:{}", url.host, url.port) };
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: lm-worker\r\nConnection: close\r\n",
        url.path
    );
    if let Some(b) = body {
        req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    if let Some(b) = body { req.push_str(b); }
    stream.write_all(req.as_bytes()).map_err(|e| format!("发送请求失败：{e}"))?;
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf).map_err(|e| format!("读取响应失败：{e}"))?;
    let text = String::from_utf8_lossy(&buf[..n]);
    let status: u16 = text.split_whitespace().nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("响应不是 HTTP：{}", text.chars().take(80).collect::<String>()))?;
    Ok(status)
}

// ---------------------------------------------------------------------------
// 各动作
// ---------------------------------------------------------------------------

fn act_url(cfg: &Value) -> StepOutcome {
    let Some(raw) = cfg_str(cfg, &["url", "host", "target"]) else {
        return failed("url 动作缺 url 配置".into(), json!({}));
    };
    let url = match parse_url(raw) { Ok(u) => u, Err(e) => return failed(e, json!({})) };
    let method = cfg_str(cfg, &["method"]).unwrap_or("GET").trim().to_ascii_uppercase();
    let expect = cfg.get("expect_status").and_then(Value::as_u64).map(|v| v as u16);
    if url.https {
        // 无 TLS 栈：只做 TCP 连通并如实标注未验证证书/状态码，不假装 HTTP 成功。
        return match tcp_connect(&url.host, url.port, timeout(cfg, 10)) {
            Ok(_) => ok(
                format!("https://{}:{} TCP 连通（降级：未做 TLS 握手与状态码校验）", url.host, url.port),
                json!({"host": url.host, "port": url.port, "tls_verified": false,
                       "note": "Worker 无 TLS 栈，https 仅验 TCP 连通"}),
            ),
            Err(e) => failed(e, json!({"host": url.host, "port": url.port})),
        };
    }
    let body = cfg.get("body").map(|b| match b {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    match http_request(&url, &method, body.as_deref(), timeout(cfg, 10)) {
        Ok(status) => {
            let pass = expect.map(|e| e == status).unwrap_or((200..400).contains(&status));
            let detail = json!({"url": raw, "method": method, "status": status,
                                "expect_status": expect});
            if pass {
                ok(format!("{method} {raw} -> {status}"), detail)
            } else {
                failed(format!("{method} {raw} -> {status}，不符合期望"), detail)
            }
        }
        Err(e) => failed(e, json!({"url": raw, "method": method})),
    }
}

fn act_port_probe(cfg: &Value) -> StepOutcome {
    let Some(host) = cfg_str(cfg, &["host", "target"]) else {
        return failed("port_probe 缺 host 配置".into(), json!({}));
    };
    let port = cfg_u64(cfg, &["port"], 0);
    if port == 0 || port > 65535 {
        return failed("port_probe 缺合法 port 配置".into(), json!({}));
    }
    match tcp_connect(host, port as u16, timeout(cfg, 5)) {
        Ok(_) => ok(format!("{host}:{port} TCP 可达"),
            json!({"host": host, "port": port, "reachable": true})),
        Err(e) => failed(e, json!({"host": host, "port": port, "reachable": false})),
    }
}

fn act_dns(cfg: &Value) -> StepOutcome {
    let Some(host) = cfg_str(cfg, &["host", "domain", "target"]) else {
        return failed("dns 缺 host 配置".into(), json!({}));
    };
    let host = host.trim().trim_start_matches("https://").trim_start_matches("http://")
        .split('/').next().unwrap_or(host);
    match (host, 80u16).to_socket_addrs() {
        Ok(addrs) => {
            let ips: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
            if ips.is_empty() {
                return failed(format!("{host} 解析无结果"), json!({"host": host}));
            }
            if let Some(expect) = cfg_str(cfg, &["expect_contains"]) {
                if !ips.iter().any(|ip| ip.contains(expect)) {
                    return failed(format!("{host} 解析结果不含 {expect}：{}", ips.join(",")),
                        json!({"host": host, "ips": ips}));
                }
            }
            ok(format!("{host} -> {}", ips.join(", ")), json!({"host": host, "ips": ips}))
        }
        Err(e) => failed(format!("{host} 解析失败：{e}"), json!({"host": host})),
    }
}

fn act_cert_check(cfg: &Value) -> StepOutcome {
    let Some(host) = cfg_str(cfg, &["host", "domain", "target"]) else {
        return failed("cert_check 缺 host 配置".into(), json!({}));
    };
    let host = host.trim().trim_start_matches("https://").trim_start_matches("http://")
        .split('/').next().unwrap_or(host).split(':').next().unwrap_or(host);
    let port = cfg_u64(cfg, &["port"], 443) as u16;
    // 配置里登记了到期时间就按它判；没有则只验 TCP 并标注降级，不编造到期天数。
    if let Some(exp) = cfg.get("cert_expires_at").and_then(Value::as_i64) {
        let exp_ms = if exp > 10_000_000_000 { exp } else { exp * 1000 };
        let days = (exp_ms - now_ms()) / 86_400_000;
        let warn = cfg_u64(cfg, &["warn_days"], 14) as i64;
        let detail = json!({"host": host, "port": port, "days_left": days,
                            "source": "config.cert_expires_at"});
        return if days < 0 {
            failed(format!("{host} 证书已过期 {} 天", -days), detail)
        } else if days <= warn {
            failed(format!("{host} 证书剩余 {days} 天，低于预警线 {warn} 天"), detail)
        } else {
            ok(format!("{host} 证书剩余 {days} 天"), detail)
        };
    }
    match tcp_connect(host, port, timeout(cfg, 10)) {
        Ok(_) => ok(
            format!("{host}:{port} TCP 连通（降级：未做 TLS 握手，证书到期未校验）"),
            json!({"host": host, "port": port, "tls_verified": false,
                   "note": "Worker 无 TLS 栈，cert_check 降级为 TCP 探活"}),
        ),
        Err(e) => failed(e, json!({"host": host, "port": port})),
    }
}

fn act_disk_analysis(cfg: &Value) -> StepOutcome {
    let raw = cfg_str(cfg, &["path", "dir"]).map(str::to_string)
        .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let root = PathBuf::from(&raw);
    if !root.exists() {
        return failed(format!("路径不存在：{raw}"), json!({"path": raw}));
    }
    const MAX_ENTRIES: usize = 200_000;
    let mut total: u64 = 0;
    let mut files: u64 = 0;
    let mut largest: Vec<(u64, String)> = Vec::new();
    let mut stack = vec![root.clone()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES { break; }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                files += 1;
                total += meta.len();
                largest.push((meta.len(), path.display().to_string()));
            }
        }
        if seen > MAX_ENTRIES { break; }
    }
    largest.sort_by(|a, b| b.0.cmp(&a.0));
    largest.truncate(5);
    let detail = json!({
        "path": raw, "total_bytes": total, "file_count": files,
        "truncated": seen > MAX_ENTRIES,
        "largest": largest.iter().map(|(s, p)| json!({"path": p, "size": s})).collect::<Vec<_>>(),
    });
    // 使用率阈值：用 lm-monitor 磁盘清单里挂载点为该路径最长前缀的一块。
    let threshold = cfg.get("threshold_percent").and_then(Value::as_f64).unwrap_or(0.0);
    if threshold > 0.0 {
        if let Some(used) = disk_used_percent_for(&root) {
            if used >= threshold {
                return failed(format!("{raw} 所在磁盘已用 {used:.1}%，超阈值 {threshold:.1}%"),
                    json!({"path": raw, "disk_used_percent": used, "total_bytes": total}));
            }
        }
    }
    ok(format!("{raw} 共 {files} 个文件、{total} 字节"), detail)
}

pub fn disk_used_percent_for(path: &Path) -> Option<f64> {
    let mut collector = lm_monitor::LocalCollector::new();
    let sample = collector.sample(lm_monitor::SampleOptions {
        include_processes: false, process_limit: 0,
        sort: lm_monitor::ProcessSort::Cpu,
    });
    sample.disks.iter()
        .filter(|d| path.starts_with(&d.mount_point))
        .max_by_key(|d| d.mount_point.len())
        .map(|d| d.used_percent)
}

fn act_health(cfg: &Value) -> StepOutcome {
    let mut collector = lm_monitor::LocalCollector::new();
    let sample = collector.sample(lm_monitor::SampleOptions {
        include_processes: false, process_limit: 0,
        sort: lm_monitor::ProcessSort::Cpu,
    });
    let disk_used = sample.disks.iter().find(|d| d.mount_point == "/")
        .or_else(|| sample.disks.iter().max_by_key(|d| d.total_bytes))
        .map(|d| d.used_percent).unwrap_or(0.0);
    let detail = json!({
        "cpu_percent": sample.cpu_usage_percent,
        "memory_percent": sample.memory.used_percent,
        "disk_used_percent": disk_used,
        "load_average": sample.load_average,
        "uptime_secs": sample.uptime_secs,
    });
    let thresholds = cfg.get("thresholds").cloned().unwrap_or(Value::Null);
    let mut breaches = Vec::new();
    for (key, value, label) in [
        ("cpu", sample.cpu_usage_percent, "CPU"),
        ("memory", sample.memory.used_percent, "内存"),
        ("disk", disk_used, "磁盘"),
    ] {
        if let Some(limit) = thresholds.get(key).and_then(Value::as_f64) {
            if value >= limit {
                breaches.push(format!("{label} {value:.1}% ≥ 阈值 {limit:.1}%"));
            }
        }
    }
    if breaches.is_empty() {
        ok(format!("本机健康：CPU {:.1}% 内存 {:.1}% 磁盘 {:.1}%",
            sample.cpu_usage_percent, sample.memory.used_percent, disk_used), detail)
    } else {
        failed(format!("本机指标超阈值：{}", breaches.join("；")), detail)
    }
}

fn act_notify(paths: &Paths, task_id: &str, cfg: &Value) -> StepOutcome {
    let title = cfg_str(cfg, &["title"]).unwrap_or("LmDesk Worker 通知").to_string();
    let text = cfg_str(cfg, &["text", "message", "body"]).unwrap_or("").to_string();
    let level = cfg_str(cfg, &["level"]).unwrap_or("info").to_string();
    if let Some(webhook) = cfg_str(cfg, &["webhook_url", "webhook", "url"]) {
        let url = match parse_url(webhook) {
            Ok(u) => u,
            Err(e) => return failed(e, json!({})),
        };
        if url.https {
            // https webhook 无 TLS 栈发不了：落 outbox 待 GUI/后续通道补发，如实标注。
            let _ = append_jsonl(&paths.outbox_file(), &json!({
                "id": uuid::Uuid::new_v4().to_string(), "created_at_ms": now_ms(),
                "kind": "notify", "task_id": task_id, "level": level,
                "title": title, "body": text, "delivered": false,
                "note": "https webhook 无 TLS 栈未直发，落 outbox 待补发",
            }));
            return StepOutcome { status: RecapStatus::Unknown,
                message: "https webhook 未直发（无 TLS 栈），已落 outbox 待补发".into(),
                detail: json!({"channel": "webhook", "delivered": false}) };
        }
        let payload = json!({"title": title, "text": text, "level": level,
                             "source": "lm-worker", "task_id": task_id}).to_string();
        return match http_request(&url, "POST", Some(&payload), timeout(cfg, 10)) {
            Ok(status) if (200..300).contains(&status) => changed(
                format!("webhook 通知已发送（{status}）"),
                json!({"channel": "webhook", "status": status, "delivered": true})),
            Ok(status) => failed(format!("webhook 返回 {status}"),
                json!({"channel": "webhook", "status": status, "delivered": false})),
            Err(e) => failed(e, json!({"channel": "webhook", "delivered": false})),
        };
    }
    // 无 webhook：落 outbox，GUI 打开补看（feed/toast 的无人值守形态）。
    match append_jsonl(&paths.outbox_file(), &json!({
        "id": uuid::Uuid::new_v4().to_string(), "created_at_ms": now_ms(),
        "kind": "notify", "task_id": task_id, "level": level,
        "title": title, "body": text, "delivered": false,
    })) {
        Ok(()) => changed("通知已落 outbox，GUI 打开补看".into(),
            json!({"channel": "outbox", "delivered": false})),
        Err(e) => failed(format!("写 outbox 失败：{e}"), json!({})),
    }
}

fn act_condition(cfg: &Value) -> StepOutcome {
    // 条件表达式求值在执行引擎层；Worker 只认字面 true/false，其余如实 skipped。
    match cfg_str(cfg, &["expr", "expression"]).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("true") => ok("条件成立".into(), json!({})),
        Some("false") => failed("条件不成立".into(), json!({})),
        _ => skipped("条件表达式求值待执行引擎接入，Worker 不臆测".into()),
    }
}

fn act_backup_files(cfg: &Value) -> StepOutcome {
    let mut sources: Vec<PathBuf> = Vec::new();
    if let Some(arr) = cfg.get("sources").and_then(Value::as_array) {
        sources.extend(arr.iter().filter_map(Value::as_str).map(PathBuf::from));
    }
    if let Some(s) = cfg_str(cfg, &["source", "path", "local_path"]) {
        sources.push(PathBuf::from(s));
    }
    let Some(dest_raw) = cfg_str(cfg, &["dest_dir", "dest", "dir", "target_dir"]) else {
        return failed("backup_files 缺 dest_dir 配置".into(), json!({}));
    };
    if sources.is_empty() {
        return failed("backup_files 缺 sources 配置".into(), json!({}));
    }
    let dest_dir = PathBuf::from(dest_raw);
    if let Err(e) = std::fs::create_dir_all(&dest_dir) {
        return failed(format!("创建备份目录失败：{e}"), json!({"dest_dir": dest_raw}));
    }
    // 展开源文件清单：(源路径, 目标相对路径)
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    for src in &sources {
        if src.is_file() {
            if let Some(name) = src.file_name() {
                plan.push((src.clone(), PathBuf::from(name)));
            }
        } else if src.is_dir() {
            let base = src.file_name().map(PathBuf::from).unwrap_or_default();
            let mut stack = vec![src.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.is_file() {
                        if let Ok(rel) = p.strip_prefix(src) {
                            plan.push((p.clone(), base.join(rel)));
                        }
                    }
                }
            }
        } else {
            return failed(format!("备份源不存在：{}", src.display()),
                json!({"source": src.display().to_string()}));
        }
    }
    plan.sort();
    let mut copied = 0usize;
    let mut unchanged = 0usize;
    let mut manifest: Vec<Value> = Vec::new();
    for (src, rel) in &plan {
        let dest = dest_dir.join(rel);
        let src_digest = match stream_file_digest(src) {
            Ok(d) => d,
            Err(e) => return failed(format!("读源文件 {} 失败：{e}", src.display()), json!({})),
        };
        let same = dest.is_file()
            && stream_file_digest(&dest).map(|d| d.sha256 == src_digest.sha256).unwrap_or(false);
        if same {
            unchanged += 1; // 幂等：目标已存在同哈希报 ok，不重写
        } else {
            if let Some(parent) = dest.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return failed(format!("创建目录失败：{e}"), json!({}));
                }
            }
            if let Err(e) = std::fs::copy(src, &dest) {
                return failed(format!("复制 {} 失败：{e}", src.display()), json!({}));
            }
            copied += 1;
        }
        manifest.push(json!({"path": rel.display().to_string(),
                             "size": src_digest.size, "sha256": src_digest.sha256}));
    }
    // 清单确定性内容（无时间戳），内容不变不重写，保证连跑第二次 changed=0。
    let manifest_text = serde_json::to_string_pretty(&json!({
        "format": "lmdesk-backup-files", "files": manifest,
    })).unwrap_or_default();
    let manifest_path = dest_dir.join(".lmdesk-backup-manifest.json");
    let manifest_changed = std::fs::read_to_string(&manifest_path)
        .map(|old| old != manifest_text).unwrap_or(true);
    if manifest_changed {
        if let Err(e) = std::fs::write(&manifest_path, &manifest_text) {
            return failed(format!("写备份清单失败：{e}"), json!({}));
        }
    }
    let detail = json!({"dest_dir": dest_raw, "copied": copied, "unchanged": unchanged,
                        "manifest": manifest_path.display().to_string()});
    if copied == 0 && !manifest_changed {
        ok(format!("备份已是最新：{unchanged} 个文件同哈希未重写"), detail)
    } else {
        changed(format!("备份完成：复制 {copied} 个、未变 {unchanged} 个"), detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "lm-worker-actions-{tag}-{}", uuid::Uuid::new_v4()));
        let paths = Paths::new(dir);
        paths.ensure_dirs().unwrap();
        paths
    }

    #[test]
    fn credential_action_skipped_with_reason() {
        let paths = temp_paths("cred");
        let out = execute_step(&paths, "t1", "sql", &json!({}));
        assert_eq!(out.status, RecapStatus::Skipped);
        assert!(out.message.contains("需凭证"), "{}", out.message);
        assert_eq!(out.detail["needs_credential"], true);
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn notify_without_webhook_lands_in_outbox() {
        let paths = temp_paths("notify");
        let out = execute_step(&paths, "t1", "notify",
            &json!({"title": "标题", "text": "正文"}));
        assert_eq!(out.status, RecapStatus::Changed);
        let rows = crate::store::read_jsonl(&paths.outbox_file());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], "标题");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn backup_files_idempotent_second_run_ok() {
        let paths = temp_paths("backup");
        let src = paths.data_dir.join("src.txt");
        std::fs::write(&src, "hello").unwrap();
        let dest = paths.data_dir.join("dest");
        let cfg = json!({"sources": [src.display().to_string()],
            "dest_dir": dest.display().to_string()});
        let first = execute_step(&paths, "t1", "backup_files", &cfg);
        assert_eq!(first.status, RecapStatus::Changed);
        let second = execute_step(&paths, "t1", "backup_files", &cfg);
        assert_eq!(second.status, RecapStatus::Ok);
        assert_eq!(std::fs::read_to_string(dest.join("src.txt")).unwrap(),
            "hello");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn parse_url_variants() {
        let u = parse_url("http://127.0.0.1:8080/health").unwrap();
        assert_eq!((u.https, u.host.as_str(), u.port, u.path.as_str()),
            (false, "127.0.0.1", 8080, "/health"));
        let u = parse_url("https://example.com").unwrap();
        assert_eq!((u.https, u.port, u.path.as_str()), (true, 443, "/"));
        assert!(parse_url("ftp://example.com").is_err());
    }
}
