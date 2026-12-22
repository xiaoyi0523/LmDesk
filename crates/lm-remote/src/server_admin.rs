//! SSH01/02/03/05/08 服务器管理：概览与 SSH Config 导入预览、systemd 服务、
//! Crontab 可视化（含未来执行时间与外部修改保护）、tmux 持久会话、软件清单与连通性诊断。
//!
//! 本模块只做纯解析与远端命令构建（可单测）；真正执行由命令层经已有 SSH 连接
//! `exec_command` 下发，失败保留远端 stderr/退出码，不在此假装成功。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{RemoteError, Result};

/// POSIX shell 单引号转义：`'` -> `'\''`，其余原样包进单引号。
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn invalid(msg: impl Into<String>) -> RemoteError {
    RemoteError::InvalidParams(msg.into())
}

/// 校验 systemd 单元名 / tmux 会话名等标识：字母数字与 `._@:-`，防命令注入。
pub fn check_unit_name(name: &str, kind: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '@' | ':' | '-'))
        || name.starts_with('-')
    {
        return Err(invalid(format!("{kind}名称无效: {name:?}")));
    }
    Ok(())
}

// ---------- SSH01 服务器概览 + SSH Config 导入 ----------

/// 概览采集命令：分段标记 LM_，每段容错（缺工具不拖垮整次采集）。
pub const OVERVIEW_COMMAND: &str = "echo LM_OS; (cat /etc/os-release 2>/dev/null | grep -E '^(PRETTY_NAME|NAME|VERSION_ID)='); uname -srm 2>/dev/null; \
echo LM_HOST; hostname 2>/dev/null; hostname -f 2>/dev/null; \
echo LM_UPTIME; cat /proc/uptime 2>/dev/null; uptime -p 2>/dev/null; \
echo LM_CPU; grep -m1 'model name' /proc/cpuinfo 2>/dev/null; grep -c ^processor /proc/cpuinfo 2>/dev/null; \
echo LM_MEM; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo 2>/dev/null; \
echo LM_NET; ip -o -4 addr show scope global 2>/dev/null || ifconfig 2>/dev/null | grep -E 'inet '; \
echo LM_DISK; df -kP / 2>/dev/null | tail -n 1; \
echo LM_SVC; systemctl is-system-running 2>/dev/null; systemctl --failed --no-legend --plain 2>/dev/null | head -n 20; \
echo LM_TZ; timedatectl show -p Timezone --value 2>/dev/null || cat /etc/timezone 2>/dev/null; date '+%Y-%m-%d %H:%M:%S %Z %z' 2>/dev/null";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerOverview {
    pub hostname: String,
    pub fqdn: String,
    pub os_name: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_model: String,
    pub cpu_cores: u32,
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub swap_total_kb: u64,
    pub uptime_secs: f64,
    pub uptime_text: String,
    /// 网卡 IPv4 地址，如 `eth0 192.168.1.10/24`。
    pub addresses: Vec<String>,
    pub disk_total_kb: u64,
    pub disk_used_kb: u64,
    pub disk_mount: String,
    /// systemd 总状态（running/degraded/...），无 systemd 时为空并在 notes 说明。
    pub system_state: String,
    pub failed_units: Vec<String>,
    pub timezone: String,
    pub server_time: String,
    /// 采集缺失项说明（缺工具/无权限），不把未知显示为正常。
    pub notes: Vec<String>,
}

fn sections(output: &str) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cur = String::new();
    for line in output.lines() {
        if let Some(name) = line.strip_prefix("LM_") {
            if name.chars().all(|c| c.is_ascii_uppercase() || c == '_') && !name.is_empty() {
                cur = name.to_string();
                map.entry(cur.clone()).or_default();
                continue;
            }
        }
        if !cur.is_empty() {
            map.entry(cur.clone()).or_default().push(line.to_string());
        }
    }
    map
}

pub fn parse_overview(output: &str) -> ServerOverview {
    let sec = sections(output);
    let get = |k: &str| sec.get(k).cloned().unwrap_or_default();
    let mut o = ServerOverview::default();
    for line in get("OS") {
        if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            o.os_name = v.trim_matches('"').to_string();
        } else if o.os_name.is_empty() {
            if let Some(v) = line.strip_prefix("NAME=") {
                o.os_name = v.trim_matches('"').to_string();
            }
        } else if line.contains(' ') && o.kernel.is_empty() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 {
                o.kernel = format!("{} {}", parts[0], parts[1]);
                o.arch = parts[2].to_string();
            }
        }
    }
    // uname 行可能在 PRETTY_NAME 缺失时是第一行
    if o.kernel.is_empty() {
        for line in get("OS") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 && !line.contains('=') {
                o.kernel = format!("{} {}", parts[0], parts[1]);
                o.arch = parts[2].to_string();
                break;
            }
        }
    }
    let host = get("HOST");
    o.hostname = host.first().cloned().unwrap_or_default().trim().to_string();
    o.fqdn = host.get(1).cloned().unwrap_or_default().trim().to_string();
    for line in get("UPTIME") {
        let t = line.trim();
        if let Some(first) = t.split_whitespace().next() {
            if let Ok(v) = first.parse::<f64>() {
                o.uptime_secs = v;
                continue;
            }
        }
        if t.starts_with("up ") {
            o.uptime_text = t.to_string();
        }
    }
    for line in get("CPU") {
        if let Some((_, v)) = line.split_once(':') {
            if o.cpu_model.is_empty() {
                o.cpu_model = v.trim().to_string();
            }
        } else if let Ok(n) = line.trim().parse::<u32>() {
            o.cpu_cores = n;
        }
    }
    for line in get("MEM") {
        let mut it = line.split_whitespace();
        let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
        let n: u64 = v.parse().unwrap_or(0);
        match k {
            "MemTotal:" => o.mem_total_kb = n,
            "MemAvailable:" => o.mem_available_kb = n,
            "SwapTotal:" => o.swap_total_kb = n,
            _ => {}
        }
    }
    for line in get("NET") {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        // ip -o: "2: eth0    inet 192.168.1.10/24 brd ..."
        let parts: Vec<&str> = t.split_whitespace().collect();
        if let Some(pos) = parts.iter().position(|p| *p == "inet") {
            if let Some(addr) = parts.get(pos + 1) {
                let iface = parts.get(1).map(|s| s.trim_end_matches(':')).unwrap_or("");
                o.addresses.push(format!("{iface} {addr}").trim().to_string());
                continue;
            }
        }
        o.addresses.push(t.to_string());
    }
    if let Some(line) = get("DISK").into_iter().next() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() >= 6 {
            o.disk_total_kb = p[1].parse().unwrap_or(0);
            o.disk_used_kb = p[2].parse().unwrap_or(0);
            o.disk_mount = p[5].to_string();
        }
    }
    let svc = get("SVC");
    if let Some(first) = svc.first() {
        let t = first.trim();
        if !t.is_empty() && !t.contains(char::is_whitespace) {
            o.system_state = t.to_string();
        }
    }
    for line in svc.iter().skip(1) {
        let unit = line.split_whitespace().next().unwrap_or("");
        if unit.ends_with(".service") || unit.contains('.') {
            o.failed_units.push(unit.to_string());
        }
    }
    if o.system_state.is_empty() {
        o.notes.push("未取得 systemd 总状态（目标机可能无 systemd 或无权限）".into());
    }
    let tz = get("TZ");
    o.timezone = tz.first().cloned().unwrap_or_default().trim().to_string();
    o.server_time = tz.get(1).cloned().unwrap_or_default().trim().to_string();
    if o.os_name.is_empty() {
        o.notes.push("未取得操作系统发行版信息（/etc/os-release 不可读）".into());
    }
    if o.addresses.is_empty() {
        o.notes.push("未取得网卡 IPv4 地址（ip/ifconfig 不可用或无全局地址）".into());
    }
    o
}

/// SSH Config 中的一个 Host 段（导入预览用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity_file: String,
    pub proxy_jump: String,
    /// 与已有连接/同文件其它 Host 的冲突说明；空表示无冲突。
    pub conflicts: Vec<String>,
    /// 通配符 Host（* / ?）不能直接导入为单连接，标记跳过原因。
    pub skip_reason: String,
}

/// 解析 ~/.ssh/config 文本。`existing_aliases` 为连接库已有名称（大小写不敏感比对）。
/// Include 指令不展开（预览中以冲突/提示形式说明需手动确认），避免静默漏读。
pub fn parse_ssh_config(text: &str, existing_aliases: &[String]) -> Vec<SshConfigHost> {
    let mut hosts: Vec<SshConfigHost> = Vec::new();
    let mut cur: Option<SshConfigHost> = None;
    let mut includes: Vec<String> = Vec::new();
    let flush = |cur: &mut Option<SshConfigHost>, hosts: &mut Vec<SshConfigHost>| {
        if let Some(h) = cur.take() {
            hosts.push(h);
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // 关键字与值以空白或 = 分隔
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim().trim_start_matches('=').trim().to_string()),
            None => continue,
        };
        match key.as_str() {
            "host" => {
                flush(&mut cur, &mut hosts);
                // 一行多个别名：取第一个为导入名，其余记冲突提示
                let aliases: Vec<&str> = value.split_whitespace().collect();
                let mut h = SshConfigHost {
                    alias: aliases.first().copied().unwrap_or("").to_string(),
                    port: 22,
                    ..Default::default()
                };
                if aliases.len() > 1 {
                    h.conflicts.push(format!("同一 Host 段含多个别名（{}），导入时仅用第一个", aliases.join("、")));
                }
                if h.alias.contains('*') || h.alias.contains('?') || h.alias.starts_with('!') {
                    h.skip_reason = "通配符/否定 Host 段是匹配规则，不能导入为单个连接".into();
                }
                cur = Some(h);
            }
            "include" => includes.push(value),
            "match" => {
                flush(&mut cur, &mut hosts);
                cur = None;
            }
            _ => {
                if let Some(h) = cur.as_mut() {
                    match key.as_str() {
                        "hostname" => h.hostname = value,
                        "user" => h.user = value,
                        "port" => {
                            if let Ok(p) = value.parse::<u16>() {
                                if p > 0 {
                                    h.port = p;
                                }
                            } else {
                                h.conflicts.push(format!("Port 值无效: {value}"));
                            }
                        }
                        "identityfile" => {
                            if h.identity_file.is_empty() {
                                h.identity_file = value;
                            } else {
                                h.conflicts.push(format!("多个 IdentityFile，导入仅保留第一个，另有 {value}"));
                            }
                        }
                        "proxyjump" => h.proxy_jump = value,
                        _ => {}
                    }
                }
            }
        }
    }
    flush(&mut cur, &mut hosts);
    // 冲突标注：同文件重复别名、与已有连接同名、缺 HostName
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for h in &hosts {
        *seen.entry(h.alias.to_ascii_lowercase()).or_default() += 1;
    }
    for h in &mut hosts {
        if seen.get(&h.alias.to_ascii_lowercase()).copied().unwrap_or(0) > 1 {
            h.conflicts.push("配置文件内别名重复，SSH 实际取先匹配段的值".into());
        }
        if existing_aliases.iter().any(|a| a.eq_ignore_ascii_case(&h.alias)) {
            h.conflicts.push("连接库已有同名连接，导入将产生重名（请改名或跳过）".into());
        }
        if h.hostname.is_empty() && h.skip_reason.is_empty() {
            h.hostname = h.alias.clone();
            h.conflicts.push("未写 HostName，将以别名作为主机名".into());
        }
        if !h.proxy_jump.is_empty() {
            h.conflicts.push(format!("含 ProxyJump（{}），导入后需在连接配置中确认跳板", h.proxy_jump));
        }
        if !includes.is_empty() && h.skip_reason.is_empty() {
            h.conflicts.push(format!("配置文件含 Include（{}），本次预览未展开被包含文件", includes.join("、")));
        }
    }
    hosts
}

// ---------- SSH02 systemd 服务 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SystemdUnit {
    pub name: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
    /// enabled/disabled/static/masked/...（list-unit-files 合并；未知为空）
    pub enabled_state: String,
}

pub const SYSTEMD_LIST_COMMAND: &str = "systemctl list-units --type=service --all --no-legend --plain --no-pager 2>&1; echo LM_ENABLED; systemctl list-unit-files --type=service --no-legend --plain --no-pager 2>/dev/null";

pub fn parse_systemd_units(output: &str) -> Vec<SystemdUnit> {
    let mut enabled: BTreeMap<String, String> = BTreeMap::new();
    let mut units: Vec<SystemdUnit> = Vec::new();
    let mut in_enabled = false;
    for line in output.lines() {
        if line.trim() == "LM_ENABLED" {
            in_enabled = true;
            continue;
        }
        let t = line.trim().trim_start_matches('●').trim();
        if t.is_empty() {
            continue;
        }
        let parts: Vec<&str> = t.split_whitespace().collect();
        if in_enabled {
            if parts.len() >= 2 && parts[0].ends_with(".service") {
                enabled.insert(parts[0].to_string(), parts[1].to_string());
            }
            continue;
        }
        if parts.len() >= 4 && parts[0].ends_with(".service") {
            units.push(SystemdUnit {
                name: parts[0].to_string(),
                load: parts[1].to_string(),
                active: parts[2].to_string(),
                sub: parts[3].to_string(),
                description: parts[4..].join(" "),
                enabled_state: String::new(),
            });
        }
    }
    for u in &mut units {
        if let Some(e) = enabled.get(&u.name) {
            u.enabled_state = e.clone();
        }
    }
    // list-unit-files 有而 list-units 没有的（未加载）也列出
    for (name, state) in enabled {
        if !units.iter().any(|u| u.name == name) {
            units.push(SystemdUnit {
                name,
                load: "not-loaded".into(),
                active: "inactive".into(),
                sub: "dead".into(),
                description: String::new(),
                enabled_state: state,
            });
        }
    }
    units.sort_by(|a, b| a.name.cmp(&b.name));
    units
}

/// systemd 动作命令。动作后由调用方重新 list 读取状态（本函数只构建命令）。
pub fn systemd_action_command(unit: &str, action: &str) -> Result<String> {
    check_unit_name(unit, "服务")?;
    let verb = match action {
        "start" | "stop" | "restart" | "reload" | "enable" | "disable" => action,
        other => return Err(invalid(format!("未知 systemd 操作: {other}"))),
    };
    Ok(format!("systemctl {verb} -- {}", shell_quote(unit)))
}

pub fn systemd_logs_command(unit: &str, lines: u32) -> Result<String> {
    check_unit_name(unit, "服务")?;
    let lines = lines.clamp(1, 5000);
    Ok(format!(
        "journalctl -u {} -n {lines} --no-pager -o short-iso 2>&1",
        shell_quote(unit)
    ))
}

// ---------- SSH03 Crontab ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CronEntry {
    pub raw: String,
    pub schedule: String,
    pub command: String,
    pub comment: String,
    pub is_env: bool,
    pub valid: bool,
    pub error: String,
}

pub const CRON_READ_COMMAND: &str = "echo LM_TZ; timedatectl show -p Timezone --value 2>/dev/null || cat /etc/timezone 2>/dev/null; date '+%Y-%m-%d %H:%M:%S %Z'; echo LM_CRON; crontab -l 2>&1; echo LM_EXIT:$?";

const CRON_ALIASES: &[(&str, &str)] = &[
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
    ("@monthly", "0 0 1 * *"),
    ("@weekly", "0 0 * * 0"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@hourly", "0 * * * *"),
];

/// 解析单个 cron 字段为允许值集合。支持 *、*/n、a、a-b、a-b/n、逗号列表、月份/星期英文名。
fn cron_field(field: &str, min: u32, max: u32, names: &[&str]) -> Result<Vec<u32>> {
    let mut out: Vec<u32> = Vec::new();
    for part in field.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(invalid(format!("cron 字段为空段: {field}")));
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s.parse().map_err(|_| invalid(format!("cron 步长无效: {part}")))?;
                if step == 0 {
                    return Err(invalid(format!("cron 步长不能为 0: {part}")));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let value = |v: &str| -> Result<u32> {
            if let Ok(n) = v.parse::<u32>() {
                return Ok(n);
            }
            let lower = v.to_ascii_lowercase();
            names
                .iter()
                .position(|n| *n == lower)
                .map(|i| min + i as u32)
                .ok_or_else(|| invalid(format!("cron 值无效: {v}")))
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (value(a)?, value(b)?)
        } else {
            let v = value(range)?;
            (v, v)
        };
        if lo < min || hi > max || lo > hi {
            return Err(invalid(format!("cron 范围越界: {part}（允许 {min}-{max}）")));
        }
        let mut v = lo;
        while v <= hi {
            if !out.contains(&v) {
                out.push(v);
            }
            v += step;
        }
    }
    out.sort_unstable();
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub struct CronSchedule {
    pub minutes: Vec<u32>,
    pub hours: Vec<u32>,
    pub dom: Vec<u32>,
    pub months: Vec<u32>,
    pub dow: Vec<u32>,
    pub dom_restricted: bool,
    pub dow_restricted: bool,
}

pub fn parse_cron_schedule(schedule: &str) -> Result<CronSchedule> {
    let schedule = schedule.trim();
    let expanded = CRON_ALIASES
        .iter()
        .find(|(a, _)| *a == schedule.to_ascii_lowercase())
        .map(|(_, v)| *v)
        .unwrap_or(schedule);
    if expanded == "@reboot" {
        return Err(invalid("@reboot 无固定执行时间"));
    }
    let f: Vec<&str> = expanded.split_whitespace().collect();
    if f.len() != 5 {
        return Err(invalid(format!("cron 表达式需 5 段（分 时 日 月 周）: {schedule}")));
    }
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let dows = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    let mut dow = cron_field(f[4], 0, 7, &dows)?;
    // 7 与 0 同为周日
    if dow.contains(&7) {
        dow.retain(|v| *v != 7);
        if !dow.contains(&0) {
            dow.push(0);
            dow.sort_unstable();
        }
    }
    Ok(CronSchedule {
        minutes: cron_field(f[0], 0, 59, &[])?,
        hours: cron_field(f[1], 0, 23, &[])?,
        dom: cron_field(f[2], 1, 31, &[])?,
        months: cron_field(f[3], 1, 12, &months)?,
        dow,
        dom_restricted: f[2] != "*",
        dow_restricted: f[4] != "*",
    })
}

/// 从 `from`（服务器本地时间，NaiveDateTime 语义）起的未来 n 次执行时间。
/// 日/周同时受限时按 Vixie cron 语义取或。最多向前扫 4 年防死循环。
pub fn cron_next_runs(
    schedule: &str,
    from: chrono::NaiveDateTime,
    count: usize,
) -> Result<Vec<chrono::NaiveDateTime>> {
    use chrono::{Datelike, Timelike};
    let s = parse_cron_schedule(schedule)?;
    let mut out = Vec::new();
    // 从下一分钟整点开始
    let mut t = from + chrono::Duration::minutes(1);
    t = t.with_second(0).and_then(|x| x.with_nanosecond(0)).unwrap_or(t);
    let limit = from + chrono::Duration::days(366 * 4);
    while out.len() < count && t <= limit {
        let dom_ok = s.dom.contains(&t.day());
        let dow_ok = s.dow.contains(&t.weekday().num_days_from_sunday());
        let day_ok = if s.dom_restricted && s.dow_restricted {
            dom_ok || dow_ok
        } else {
            dom_ok && dow_ok
        };
        if s.months.contains(&t.month())
            && day_ok
            && s.hours.contains(&t.hour())
            && s.minutes.contains(&t.minute())
        {
            out.push(t);
        }
        t += chrono::Duration::minutes(1);
    }
    Ok(out)
}

pub fn parse_crontab(text: &str) -> Vec<CronEntry> {
    let mut entries = Vec::new();
    let mut pending_comment = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(c) = line.strip_prefix('#') {
            pending_comment = c.trim().to_string();
            continue;
        }
        // 环境变量行 NAME=value（等号前无空格且非 cron 段）
        let is_env = {
            let first = line.split_whitespace().next().unwrap_or("");
            first.contains('=')
                && first
                    .split('=')
                    .next()
                    .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        };
        if is_env {
            entries.push(CronEntry {
                raw: raw.to_string(),
                schedule: String::new(),
                command: line.to_string(),
                comment: std::mem::take(&mut pending_comment),
                is_env: true,
                valid: true,
                error: String::new(),
            });
            continue;
        }
        let (schedule, command) = if line.starts_with('@') {
            match line.split_once(char::is_whitespace) {
                Some((a, c)) => (a.to_string(), c.trim().to_string()),
                None => (line.to_string(), String::new()),
            }
        } else {
            let parts: Vec<&str> = line.splitn(6, char::is_whitespace).filter(|p| !p.is_empty()).collect();
            if parts.len() >= 6 {
                (parts[..5].join(" "), parts[5].trim().to_string())
            } else {
                (line.to_string(), String::new())
            }
        };
        let (valid, error) = if command.is_empty() {
            (false, "缺少要执行的命令".to_string())
        } else {
            match parse_cron_schedule(&schedule) {
                Ok(_) => (true, String::new()),
                Err(e) if schedule == "@reboot" => (true, e.to_string()),
                Err(e) => (false, e.to_string()),
            }
        };
        entries.push(CronEntry {
            raw: raw.to_string(),
            schedule,
            command,
            comment: std::mem::take(&mut pending_comment),
            is_env: false,
            valid,
            error,
        });
    }
    entries
}

/// 简单行级差异（保存前预览）：返回 (仅旧有, 仅新有)。
pub fn line_diff(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    let old_lines: Vec<&str> = old.lines().map(str::trim_end).collect();
    let new_lines: Vec<&str> = new.lines().map(str::trim_end).collect();
    let removed = old_lines
        .iter()
        .filter(|l| !new_lines.contains(l))
        .map(|l| l.to_string())
        .collect();
    let added = new_lines
        .iter()
        .filter(|l| !old_lines.contains(l))
        .map(|l| l.to_string())
        .collect();
    (removed, added)
}

/// 写 crontab 命令：先把当前内容与期望的旧内容比对（外部已修改则退出码 9 阻止覆盖），
/// 再经临时文件 + `crontab <file>` 安装。内容走 heredoc 定界符防展开。
pub fn cron_write_command(expected_old: &str, new_content: &str) -> Result<String> {
    for e in parse_crontab(new_content) {
        if !e.valid {
            return Err(invalid(format!("crontab 行无效「{}」: {}", e.raw.trim(), e.error)));
        }
    }
    if new_content.contains("LM_CRON_EOF") || expected_old.contains("LM_CRON_EOF") {
        return Err(invalid("crontab 内容包含保留定界符 LM_CRON_EOF"));
    }
    // 无 crontab 时 `crontab -l` 报错且输出 "no crontab for ..."：统一归一为空再比对
    Ok(format!(
        "cur=$(crontab -l 2>/dev/null || true); \
expected=$(cat <<'LM_CRON_EOF'\n{expected_old}\nLM_CRON_EOF\n); \
if [ \"$(printf %s \"$cur\" | sed -e 's/[[:space:]]*$//')\" != \"$(printf %s \"$expected\" | sed -e 's/[[:space:]]*$//')\" ]; then \
echo 'LM_CRON_CONFLICT: crontab 已被外部修改，已阻止覆盖，请刷新后重试' >&2; exit 9; fi; \
tmp=$(mktemp) && cat > \"$tmp\" <<'LM_CRON_EOF'\n{new_content}\nLM_CRON_EOF\ncrontab \"$tmp\"; rc=$?; rm -f \"$tmp\"; exit $rc"
    ))
}

// ---------- SSH05 tmux 持久会话 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TmuxSession {
    pub name: String,
    pub windows: u32,
    pub attached: bool,
    pub created: String,
}

pub const TMUX_LIST_COMMAND: &str = "command -v tmux >/dev/null 2>&1 || { echo LM_NO_TMUX; exit 0; }; tmux list-sessions -F '#{session_name}\t#{session_windows}\t#{session_attached}\t#{session_created_string}' 2>&1";

pub fn parse_tmux_sessions(output: &str) -> Result<Vec<TmuxSession>> {
    if output.contains("LM_NO_TMUX") {
        return Err(RemoteError::Unsupported(
            "远端未安装 tmux，无法使用持久会话（请先在服务器安装 tmux）".into(),
        ));
    }
    if output.contains("no server running") || output.contains("no sessions") {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for line in output.lines() {
        let p: Vec<&str> = line.split('\t').collect();
        if p.len() >= 3 {
            out.push(TmuxSession {
                name: p[0].to_string(),
                windows: p[1].parse().unwrap_or(0),
                attached: p[2] != "0",
                created: p.get(3).copied().unwrap_or("").to_string(),
            });
        }
    }
    Ok(out)
}

/// tmux 动作：create（后台新建）/ attach 命令（供终端执行）/ detach / kill（终止）/ rename。
/// 分离与终止严格区分：detach 只断开客户端，会话与任务继续；kill 才结束会话。
pub fn tmux_command(action: &str, name: &str, extra: &str) -> Result<String> {
    check_unit_name(name, "tmux 会话")?;
    let q = shell_quote(name);
    Ok(match action {
        "create" => {
            if extra.trim().is_empty() {
                format!("tmux new-session -d -s {q}")
            } else {
                format!("tmux new-session -d -s {q} {}", shell_quote(extra))
            }
        }
        // 终端内执行：断网重连后再次 attach 即回到原会话
        "attach" => format!("tmux attach-session -t {q}"),
        "detach" => format!("tmux detach-client -s {q}"),
        "kill" => format!("tmux kill-session -t {q}"),
        "rename" => {
            check_unit_name(extra, "tmux 新会话")?;
            format!("tmux rename-session -t {q} {}", shell_quote(extra))
        }
        other => return Err(invalid(format!("未知 tmux 操作: {other}"))),
    })
}

// ---------- SSH08 软件清单 / DNS / 连通性诊断 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SoftwareItem {
    pub name: String,
    pub version: String,
    pub source: String,
}

/// 软件清单命令：dpkg/rpm 优先，其次常见运行时版本探测。每行 `name\tversion\tsource`。
pub const SOFTWARE_COMMAND: &str = "if command -v dpkg-query >/dev/null 2>&1; then dpkg-query -W -f='${Package}\\t${Version}\\tdpkg\\n' 2>/dev/null | head -n 500; \
elif command -v rpm >/dev/null 2>&1; then rpm -qa --qf '%{NAME}\\t%{VERSION}-%{RELEASE}\\trpm\\n' 2>/dev/null | head -n 500; fi; \
for c in docker nginx mysql psql redis-server node python3 java go rustc git curl openssl; do \
v=$($c --version 2>/dev/null | head -n 1); [ -n \"$v\" ] && printf '%s\\t%s\\tPATH\\n' \"$c\" \"$v\"; done";

pub fn parse_software(output: &str) -> Vec<SoftwareItem> {
    let mut out = Vec::new();
    for line in output.lines() {
        let p: Vec<&str> = line.split('\t').collect();
        if p.len() >= 2 && !p[0].trim().is_empty() {
            out.push(SoftwareItem {
                name: p[0].trim().to_string(),
                version: p[1].trim().to_string(),
                source: p.get(2).copied().unwrap_or("").trim().to_string(),
            });
        }
    }
    out
}

fn check_host(host: &str) -> Result<()> {
    let h = host.trim();
    if h.is_empty()
        || h.len() > 253
        || !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
        || h.starts_with('-')
    {
        return Err(invalid(format!("主机名/IP 无效: {host:?}")));
    }
    Ok(())
}

/// DNS 解析命令（远端发起）：getent 优先，dig/nslookup 兜底。
pub fn dns_command(host: &str) -> Result<String> {
    check_host(host)?;
    let q = shell_quote(host.trim());
    Ok(format!(
        "echo LM_DNS_FROM:remote; getent ahosts {q} 2>/dev/null || getent hosts {q} 2>/dev/null || \
dig +short {q} 2>/dev/null || nslookup {q} 2>&1"
    ))
}

/// 指定服务连通性命令（远端发起）：bash /dev/tcp 探测 + 耗时，失败保留原因。
pub fn connectivity_command(host: &str, port: u16, timeout_secs: u32) -> Result<String> {
    check_host(host)?;
    if port == 0 {
        return Err(invalid("端口不能为 0"));
    }
    let timeout = timeout_secs.clamp(1, 30);
    let q = shell_quote(host.trim());
    Ok(format!(
        "echo LM_CONN_FROM:remote; start=$(date +%s%3N); \
if timeout {timeout} bash -c \"exec 3<>/dev/tcp/$1/$2\" _ {q} {port} 2>/dev/null; then \
end=$(date +%s%3N); echo \"LM_CONN_OK ms=$((end-start))\"; \
else echo \"LM_CONN_FAIL host={} port={port} timeout={timeout}s\"; exit 1; fi",
        host.trim()
    ))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DiagnosticReport {
    /// 发起方：remote（指定服务器）/ local（本机）。报告必须注明。
    pub origin: String,
    pub target: String,
    pub ok: bool,
    pub detail: String,
    pub latency_ms: Option<u64>,
}

pub fn parse_connectivity(output: &str, target: &str) -> DiagnosticReport {
    let mut r = DiagnosticReport {
        origin: "remote".into(),
        target: target.to_string(),
        ..Default::default()
    };
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("LM_CONN_OK") {
            r.ok = true;
            r.latency_ms = rest
                .split("ms=")
                .nth(1)
                .and_then(|v| v.trim().parse().ok());
            r.detail = "TCP 连接成功".into();
        } else if line.starts_with("LM_CONN_FAIL") {
            r.ok = false;
            r.detail = format!("TCP 连接失败（{}）", line.trim());
        }
    }
    if r.detail.is_empty() {
        r.detail = output.trim().chars().take(300).collect();
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_parse_full() {
        let out = "LM_OS\nPRETTY_NAME=\"Debian GNU/Linux 12\"\nLinux 6.1.0 x86_64\nLM_HOST\nweb1\nweb1.example.com\nLM_UPTIME\n123456.78 9999.0\nup 1 day, 10 hours\nLM_CPU\nmodel name : Intel Xeon\n4\nLM_MEM\nMemTotal: 16384000 kB\nMemAvailable: 8192000 kB\nSwapTotal: 2097152 kB\nLM_NET\n2: eth0    inet 192.168.1.10/24 brd 192.168.1.255 scope global eth0\nLM_DISK\n/dev/sda1 41943040 20971520 20971520 50% /\nLM_SVC\ndegraded\nnginx.service loaded failed failed A high performance web server\nLM_TZ\nAsia/Shanghai\n2026-12-22 04:00:00 CST +0800";
        let o = parse_overview(out);
        assert_eq!(o.os_name, "Debian GNU/Linux 12");
        assert_eq!(o.kernel, "Linux 6.1.0");
        assert_eq!(o.arch, "x86_64");
        assert_eq!(o.hostname, "web1");
        assert_eq!(o.cpu_cores, 4);
        assert_eq!(o.mem_total_kb, 16384000);
        assert_eq!(o.addresses, vec!["eth0 192.168.1.10/24"]);
        assert_eq!(o.system_state, "degraded");
        assert_eq!(o.failed_units, vec!["nginx.service"]);
        assert_eq!(o.timezone, "Asia/Shanghai");
        assert!(o.notes.is_empty());
    }

    #[test]
    fn ssh_config_preview_conflicts() {
        let text = "Host web\n  HostName 1.2.3.4\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_web\nHost web\n  HostName 5.6.7.8\nHost *.internal\n  User admin\nHost db\n  ProxyJump web\nInclude ~/.ssh/conf.d/*\n";
        let hosts = parse_ssh_config(text, &["db".into()]);
        assert_eq!(hosts.len(), 4);
        assert_eq!(hosts[0].port, 2222);
        assert_eq!(hosts[0].identity_file, "~/.ssh/id_web");
        assert!(hosts[0].conflicts.iter().any(|c| c.contains("重复")));
        assert!(!hosts[2].skip_reason.is_empty());
        assert!(hosts[3].conflicts.iter().any(|c| c.contains("同名")));
        assert!(hosts[3].conflicts.iter().any(|c| c.contains("ProxyJump")));
        assert_eq!(hosts[3].hostname, "db");
    }

    #[test]
    fn systemd_parse_and_commands() {
        let out = "nginx.service loaded active running A web server\n● mysql.service loaded failed failed MySQL\nLM_ENABLED\nnginx.service enabled\nmysql.service disabled\ncron.service enabled";
        let units = parse_systemd_units(out);
        assert_eq!(units.len(), 3);
        assert_eq!(units.iter().find(|u| u.name == "mysql.service").unwrap().active, "failed");
        assert_eq!(units.iter().find(|u| u.name == "cron.service").unwrap().enabled_state, "enabled");
        assert_eq!(systemd_action_command("nginx.service", "restart").unwrap(), "systemctl restart -- 'nginx.service'");
        assert!(systemd_action_command("nginx;rm -rf /", "start").is_err());
        assert!(systemd_action_command("nginx.service", "mask").is_err());
    }

    #[test]
    fn cron_next_runs_and_parse() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 12, 22)
            .unwrap()
            .and_hms_opt(4, 0, 0)
            .unwrap();
        let runs = cron_next_runs("30 2 * * *", from, 2).unwrap();
        assert_eq!(runs[0].to_string(), "2026-12-23 02:30:00");
        let runs = cron_next_runs("*/15 * * * *", from, 3).unwrap();
        assert_eq!(runs[0].to_string(), "2026-12-22 04:15:00");
        // 日/周或语义：每月 1 号或周一 09:00（2026-12-22 是周二，下一个周一 12-28）
        let runs = cron_next_runs("0 9 1 * 1", from, 1).unwrap();
        assert_eq!(runs[0].to_string(), "2026-12-28 09:00:00");
        assert!(parse_cron_schedule("61 * * * *").is_err());
        assert!(parse_cron_schedule("* * * *").is_err());
        let entries = parse_crontab("# 备份\nPATH=/usr/bin\n0 3 * * * /opt/backup.sh\nbad line\n@reboot /opt/start.sh");
        assert_eq!(entries.len(), 4);
        assert!(entries[0].is_env);
        assert_eq!(entries[0].comment, "备份"); // 注释归属下一行（环境变量行）
        assert!(!entries[2].valid);
        assert!(entries[3].valid);
    }

    #[test]
    fn cron_write_blocks_external_change_shape() {
        let cmd = cron_write_command("0 3 * * * /a.sh", "0 4 * * * /a.sh").unwrap();
        assert!(cmd.contains("LM_CRON_CONFLICT"));
        assert!(cmd.contains("exit 9"));
        assert!(cron_write_command("", "bad").is_err());
        let (removed, added) = line_diff("a\nb", "a\nc");
        assert_eq!(removed, vec!["b"]);
        assert_eq!(added, vec!["c"]);
    }

    #[test]
    fn tmux_distinguishes_detach_kill() {
        assert!(tmux_command("detach", "work", "").unwrap().contains("detach-client"));
        assert!(tmux_command("kill", "work", "").unwrap().contains("kill-session"));
        assert!(tmux_command("create", "work", "htop").unwrap().contains("'htop'"));
        assert!(tmux_command("attach", "a;id", "").is_err());
        let sessions = parse_tmux_sessions("work\t2\t1\tTue Dec 22").unwrap();
        assert!(sessions[0].attached);
        assert!(parse_tmux_sessions("LM_NO_TMUX").is_err());
        assert!(parse_tmux_sessions("no server running on /tmp/tmux").unwrap().is_empty());
    }

    #[test]
    fn diagnostics_parse_and_validate() {
        assert!(dns_command("example.com").unwrap().contains("getent"));
        assert!(dns_command("a;id").is_err());
        assert!(connectivity_command("10.0.0.1", 3306, 5).unwrap().contains("/dev/tcp"));
        assert!(connectivity_command("10.0.0.1", 0, 5).is_err());
        let r = parse_connectivity("LM_CONN_FROM:remote\nLM_CONN_OK ms=12", "10.0.0.1:3306");
        assert!(r.ok && r.latency_ms == Some(12) && r.origin == "remote");
        let items = parse_software("nginx\t1.24\tdpkg\nnode\tv20.0\tPATH");
        assert_eq!(items.len(), 2);
    }
}

// ---------- 平台探测与跨平台服务管理 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePlatform {
    LinuxSystemd,
    LinuxOpenRc,
    LinuxSysV,
    MacOs,
    Windows,
    Unknown,
}

impl RemotePlatform {
    pub fn label(&self) -> &'static str {
        match self {
            Self::LinuxSystemd => "Linux (systemd)",
            Self::LinuxOpenRc => "Linux (OpenRC)",
            Self::LinuxSysV => "Linux (SysVinit)",
            Self::MacOs => "macOS (launchd)",
            Self::Windows => "Windows (服务)",
            Self::Unknown => "未知平台",
        }
    }
}

/// 平台探测命令（POSIX shell 与 Windows cmd 均能跑完不挂起）。
pub const PLATFORM_PROBE_COMMAND: &str =
    "echo LM_UNAME; uname -s 2>/dev/null; echo LM_INIT; ps -p 1 -o comm= 2>/dev/null; \
echo LM_TOOLS; for t in systemctl rc-service service launchctl; do command -v $t >/dev/null 2>&1 && echo \"$t=yes\"; done; \
echo LM_WIN; ver 2>/dev/null; echo %OS% 2>/dev/null";

pub fn parse_platform(output: &str) -> RemotePlatform {
    let lower = output.to_ascii_lowercase();
    if lower.contains("microsoft windows") || lower.contains("windows_nt") {
        return RemotePlatform::Windows;
    }
    if lower.contains("darwin") || lower.contains("launchctl=yes") {
        return RemotePlatform::MacOs;
    }
    if lower.contains("systemctl=yes") || lower.contains("systemd") {
        return RemotePlatform::LinuxSystemd;
    }
    if lower.contains("rc-service=yes") || lower.contains("openrc") {
        return RemotePlatform::LinuxOpenRc;
    }
    if lower.contains("linux") {
        return RemotePlatform::LinuxSysV;
    }
    RemotePlatform::Unknown
}

/// 按平台列服务的命令（输出统一解析为 SystemdUnit 形状）。
pub fn service_list_command(platform: RemotePlatform) -> &'static str {
    match platform {
        RemotePlatform::LinuxSystemd => SYSTEMD_LIST_COMMAND,
        RemotePlatform::LinuxOpenRc => "rc-status -a 2>/dev/null; rc-service -l 2>/dev/null",
        RemotePlatform::LinuxSysV => "service --status-all 2>&1",
        RemotePlatform::MacOs => "launchctl list 2>/dev/null | head -n 200",
        RemotePlatform::Windows => {
            "powershell -NoProfile -Command \"Get-Service | ForEach-Object { '{0}|{1}|{2}' -f $_.Name,$_.Status,$_.DisplayName }\""
        }
        RemotePlatform::Unknown => SYSTEMD_LIST_COMMAND,
    }
}

pub fn parse_service_list(platform: RemotePlatform, output: &str) -> Vec<SystemdUnit> {
    match platform {
        RemotePlatform::LinuxSystemd | RemotePlatform::Unknown => parse_systemd_units(output),
        RemotePlatform::LinuxOpenRc => output
            .lines()
            .filter_map(|line| {
                // rc-status: " sshd [ started ]" / rc-service -l: 纯名字
                let line = line.trim();
                if line.is_empty() || line.starts_with("Runlevel") || line.contains(':') && !line.contains('[') {
                    return None;
                }
                if let Some((name, rest)) = line.split_once('[') {
                    let state = rest.trim_end_matches(']').trim();
                    Some(SystemdUnit {
                        name: name.trim().to_string(),
                        load: "loaded".into(),
                        active: if state.contains("started") { "active".into() } else { "inactive".into() },
                        sub: state.to_string(),
                        description: String::new(), enabled_state: String::new(),
                    })
                } else if line.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@')) {
                    Some(SystemdUnit {
                        name: line.to_string(), load: "loaded".into(),
                        active: "unknown".into(), sub: String::new(), description: String::new(), enabled_state: String::new(),
                    })
                } else {
                    None
                }
            })
            .collect(),
        RemotePlatform::LinuxSysV => output
            .lines()
            .filter_map(|line| {
                // service --status-all: " [ + ]  sshd" / " [ - ]  cron" / " [ ? ]  x"
                let line = line.trim();
                let rest = line.strip_prefix("[ ")?;
                let (mark, name) = rest.split_once(" ]")?;
                Some(SystemdUnit {
                    name: name.trim().to_string(),
                    load: "loaded".into(),
                    active: match mark.trim() {
                        "+" => "active".into(),
                        "-" => "inactive".into(),
                        _ => "unknown".into(),
                    },
                    sub: mark.trim().to_string(),
                    description: String::new(), enabled_state: String::new(),
                })
            })
            .collect(),
        RemotePlatform::MacOs => output
            .lines()
            .skip(1) // PID Status Label 表头
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let pid = parts.next()?;
                let _status = parts.next()?;
                let label = parts.next()?;
                Some(SystemdUnit {
                    name: label.to_string(),
                    load: "loaded".into(),
                    active: if pid == "-" { "inactive".into() } else { "active".into() },
                    sub: if pid == "-" { "stopped".into() } else { format!("pid {pid}") },
                    description: String::new(), enabled_state: String::new(),
                })
            })
            .collect(),
        RemotePlatform::Windows => output
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '|');
                let name = parts.next()?.trim();
                let status = parts.next()?.trim();
                if name.is_empty() {
                    return None;
                }
                Some(SystemdUnit {
                    name: name.to_string(),
                    load: "loaded".into(),
                    active: if status.eq_ignore_ascii_case("running") {
                        "active".into()
                    } else {
                        "inactive".into()
                    },
                    sub: status.to_ascii_lowercase(),
                    description: parts.next().unwrap_or("").trim().to_string(), enabled_state: String::new(),
                })
            })
            .collect(),
    }
}

/// 按平台生成服务操作命令（start/stop/restart/status/enable/disable）。
pub fn service_action_command(platform: RemotePlatform, unit: &str, op: &str) -> Result<String> {
    check_unit_name(unit, "服务")?;
    if !matches!(op, "start" | "stop" | "restart" | "status" | "enable" | "disable") {
        return Err(invalid(format!("未知服务操作: {op}")));
    }
    let q = shell_quote(unit);
    Ok(match platform {
        RemotePlatform::LinuxSystemd | RemotePlatform::Unknown => {
            systemd_action_command(unit, op)?
        }
        RemotePlatform::LinuxOpenRc => match op {
            "enable" => format!("rc-update add {q} default"),
            "disable" => format!("rc-update del {q} default"),
            _ => format!("rc-service {q} {op}"),
        },
        RemotePlatform::LinuxSysV => match op {
            "enable" => format!("update-rc.d {q} enable 2>/dev/null || chkconfig {q} on"),
            "disable" => format!("update-rc.d {q} disable 2>/dev/null || chkconfig {q} off"),
            _ => format!("service {q} {op}"),
        },
        RemotePlatform::MacOs => match op {
            "start" => format!("launchctl kickstart -k system/{q} 2>/dev/null || launchctl load /Library/LaunchDaemons/{q}.plist"),
            "stop" => format!("launchctl bootout system/{q} 2>/dev/null || launchctl unload /Library/LaunchDaemons/{q}.plist"),
            "restart" => format!("launchctl kickstart -k system/{q}"),
            "enable" => format!("launchctl enable system/{q}"),
            "disable" => format!("launchctl disable system/{q}"),
            _ => format!("launchctl print system/{q}"),
        },
        RemotePlatform::Windows => {
            let name = unit.replace('\'', "''");
            match op {
                "start" => format!("powershell -NoProfile -Command \"Start-Service -Name '{name}'\""),
                "stop" => format!("powershell -NoProfile -Command \"Stop-Service -Name '{name}'\""),
                "restart" => format!("powershell -NoProfile -Command \"Restart-Service -Name '{name}'\""),
                "enable" => format!("powershell -NoProfile -Command \"Set-Service -Name '{name}' -StartupType Automatic\""),
                "disable" => format!("powershell -NoProfile -Command \"Set-Service -Name '{name}' -StartupType Disabled\""),
                _ => format!("powershell -NoProfile -Command \"Get-Service -Name '{name}'\""),
            }
        }
    })
}
