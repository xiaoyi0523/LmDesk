use super::*;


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
