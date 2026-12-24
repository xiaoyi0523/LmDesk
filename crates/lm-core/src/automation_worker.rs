//! 自动化系统调度单元生成：macOS LaunchAgent plist、Windows Task
//! Scheduler XML、Linux systemd user service + timer、headless
//! lm-worker 配置与安装/卸载命令计划。
//!
//! 本模块只生成计划与文件内容，绝不实际执行安装/卸载；命令计划
//! 交给上层在用户确认后执行。睡眠/关机期间不承诺运行（见
//! SLEEP_DISCLAIMER），错过的计划靠运行中心 missed 判定补报。
//!
//! R09 两模式必须分清，不得混称「后台 Worker 已可用」：
//! - TrayKeepalive 托盘保活：已解锁的应用关窗留托盘，调度在进程内
//!   跑；退出整个应用即停。当前实现即此模式（--worker 也是隐藏
//!   GUI 拉起同一进程，见 WorkerMode::implementation）。
//! - StandaloneWorker 独立 worker：系统调度冷启动拉起。安装计划可
//!   生成，但未经真机安装/冷启动验证前 cold_start_verified 恒为
//!   false；连接库未解锁时调度只能等待，绝不为此明文存主密码。
use serde::{Deserialize, Serialize};

pub const SLEEP_DISCLAIMER: &str = "注意：电脑睡眠、关机或未登录期间，系统调度不会运行自动化任务；\
    唤醒/开机后是否补跑取决于各系统的调度策略，本应用不承诺睡眠期间运行。\
    错过的计划会在运行中心标记为「错过」，可手动补跑。";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum WorkerSchedule {
    /// 每 N 秒（LaunchAgent StartInterval / systemd OnUnitActiveSec /
    /// Windows Repetition）
    Interval { secs: u64 },
    /// 每天 HH:MM（weekday: 0=周日..6=周六，None=每天）
    Calendar { hour: u32, minute: u32, weekday: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerConfig {
    /// 单元标识，如 com.lmdesk.worker.backup（仅字母数字与 ._-）
    pub label: String,
    /// lm-worker 可执行文件绝对路径
    pub program: String,
    pub args: Vec<String>,
    pub workdir: String,
    pub log_path: String,
    pub schedule: WorkerSchedule,
    /// 关联的自动化任务 id（worker 据此取任务定义）
    pub schedule_id: String,
}

impl WorkerConfig {
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        if self.label.trim().is_empty()
            || !self.label.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        {
            errs.push(format!("label 不合法（仅字母数字与 ._-）：{}", self.label));
        }
        if self.program.trim().is_empty() {
            errs.push("program 不能为空".into());
        } else if !self.program.starts_with('/')
            && !self.program.contains(":\\")
            && !self.program.contains(":/")
        {
            errs.push(format!("program 应为绝对路径：{}", self.program));
        }
        if self.workdir.trim().is_empty() {
            errs.push("workdir 不能为空（安装计划须写明工作目录）".into());
        }
        if self.log_path.trim().is_empty() {
            errs.push("log_path 不能为空（安装计划须写明日志路径）".into());
        }
        // R09：主密码绝不进计划/参数/配置文件明文
        let secretish = |t: &str| {
            let l = t.to_ascii_lowercase();
            l.contains("password") || l.contains("master_key")
                || l.contains("主密码")
        };
        if self.args.iter().any(|a| secretish(a)) {
            errs.push("worker 参数不得携带主密码/密钥明文".into());
        }
        match &self.schedule {
            WorkerSchedule::Interval { secs } if *secs < 10 => {
                errs.push("间隔至少 10 秒，避免高频空转".into());
            }
            WorkerSchedule::Calendar { hour, minute, weekday } => {
                if *hour > 23 || *minute > 59 {
                    errs.push(format!("日历时间不合法：{hour}:{minute}"));
                }
                if weekday.map(|d| d > 6).unwrap_or(false) {
                    errs.push("weekday 须为 0(周日)..6(周六)".into());
                }
            }
            _ => {}
        }
        errs
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// macOS LaunchAgent plist 内容（~/Library/LaunchAgents/<label>.plist）
pub fn launch_agent_plist(cfg: &WorkerConfig) -> String {
    let mut args_xml = format!("        <string>{}</string>\n", xml_escape(&cfg.program));
    for a in &cfg.args {
        args_xml.push_str(&format!("        <string>{}</string>\n", xml_escape(a)));
    }
    let schedule_xml = match &cfg.schedule {
        WorkerSchedule::Interval { secs } => {
            format!("    <key>StartInterval</key>\n    <integer>{secs}</integer>\n")
        }
        WorkerSchedule::Calendar { hour, minute, weekday } => {
            let weekday_xml = weekday
                .map(|d| format!("        <key>Weekday</key>\n        <integer>{d}</integer>\n"))
                .unwrap_or_default();
            format!(
                "    <key>StartCalendarInterval</key>\n    <dict>\n{weekday_xml}        <key>Hour</key>\n        <integer>{hour}</integer>\n        <key>Minute</key>\n        <integer>{minute}</integer>\n    </dict>\n"
            )
        }
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
{args_xml}    </array>
    <key>WorkingDirectory</key>
    <string>{workdir}</string>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
{schedule_xml}    <key>RunAtLoad</key>
    <false/>
</dict>
</plist>
"#,
        label = xml_escape(&cfg.label),
        workdir = xml_escape(&cfg.workdir),
        log = xml_escape(&cfg.log_path),
    )
}

/// Windows Task Scheduler XML（schtasks /Create /XML 导入）
pub fn windows_task_xml(cfg: &WorkerConfig) -> String {
    let trigger = match &cfg.schedule {
        WorkerSchedule::Interval { secs } => {
            // Repetition 间隔 ISO8601 duration，TimeTrigger 起始时间由导入时系统补
            format!(
                "    <TimeTrigger>\n      <Repetition>\n        <Interval>PT{secs}S</Interval>\n        <StopAtDurationEnd>false</StopAtDurationEnd>\n      </Repetition>\n      <Enabled>true</Enabled>\n    </TimeTrigger>"
            )
        }
        WorkerSchedule::Calendar { hour, minute, weekday } => {
            let days = [
                "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
            ];
            let schedule = match weekday {
                Some(d) => format!(
                    "<ScheduleByWeek><DaysOfWeek><{} /></DaysOfWeek><WeeksInterval>1</WeeksInterval></ScheduleByWeek>",
                    days[(*d as usize).min(6)]
                ),
                None => "<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>".into(),
            };
            format!(
                "    <CalendarTrigger>\n      <StartBoundary>2026-01-01T{hour:02}:{minute:02}:00</StartBoundary>\n      <Enabled>true</Enabled>\n      {schedule}\n    </CalendarTrigger>"
            )
        }
    };
    let arguments = cfg.args.iter().map(|a| xml_escape(a)).collect::<Vec<_>>().join(" ");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>LmDesk 自动化 worker：{label}</Description>
  </RegistrationInfo>
  <Triggers>
{trigger}
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{program}</Command>
      <Arguments>{arguments}</Arguments>
      <WorkingDirectory>{workdir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#,
        label = xml_escape(&cfg.label),
        program = xml_escape(&cfg.program),
        workdir = xml_escape(&cfg.workdir),
    )
}

/// Linux systemd user service + timer（~/.config/systemd/user/）
pub fn systemd_units(cfg: &WorkerConfig) -> (String, String) {
    let exec = std::iter::once(cfg.program.as_str())
        .chain(cfg.args.iter().map(|s| s.as_str()))
        .map(|a| {
            if a.contains(char::is_whitespace) {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let service = format!(
        "[Unit]\nDescription=LmDesk 自动化 worker {label}\n\n\
         [Service]\nType=oneshot\nExecStart={exec}\nWorkingDirectory={workdir}\n\
         StandardOutput=append:{log}\nStandardError=append:{log}\n",
        label = cfg.label,
        workdir = cfg.workdir,
        log = cfg.log_path,
    );
    let on_calendar = match &cfg.schedule {
        WorkerSchedule::Interval { secs } => {
            format!("OnBootSec=1min\nOnUnitActiveSec={secs}s")
        }
        WorkerSchedule::Calendar { hour, minute, weekday } => {
            let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            match weekday {
                Some(d) => format!("OnCalendar={} *-*-* {hour:02}:{minute:02}:00", days[(*d as usize).min(6)]),
                None => format!("OnCalendar=*-*-* {hour:02}:{minute:02}:00"),
            }
        }
    };
    let timer = format!(
        "[Unit]\nDescription=LmDesk 自动化定时器 {label}\n\n\
         [Timer]\n{on_calendar}\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n",
        label = cfg.label,
    );
    (service, timer)
}

/// headless lm-worker 配置（JSON）：worker 无界面运行时读取。
/// 只含任务引用与路径，不含任何密钥明文（凭据走连接库加密存储）。
pub fn headless_config_json(cfg: &WorkerConfig) -> String {
    let schedule = match &cfg.schedule {
        WorkerSchedule::Interval { secs } => {
            serde_json::json!({"kind": "interval", "secs": secs})
        }
        WorkerSchedule::Calendar { hour, minute, weekday } => {
            serde_json::json!({"kind": "calendar", "hour": hour, "minute": minute, "weekday": weekday})
        }
    };
    serde_json::json!({
        "label": cfg.label,
        "schedule_id": cfg.schedule_id,
        "workdir": cfg.workdir,
        "log_path": cfg.log_path,
        "schedule": schedule,
        "headless": true,
        "mode": "standalone_worker",
        "master_password_stored": false,
        "cold_start_verified": false,
        "note": SLEEP_DISCLAIMER,
    })
    .to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerOs {
    MacOs,
    Windows,
    Linux,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub os: WorkerOs,
    /// 要写入的文件 (路径, 内容)
    pub files: Vec<(String, String)>,
    /// 安装命令计划（仅计划，上层确认后执行；本模块不执行）
    pub install_commands: Vec<String>,
    pub uninstall_commands: Vec<String>,
    pub disclaimer: String,
}

/// R09 运行模式：托盘保活 vs 独立 worker，界面必须分开如实展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerMode {
    TrayKeepalive,
    StandaloneWorker,
}
impl WorkerMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::TrayKeepalive => "托盘保活（已解锁应用关窗常驻）",
            Self::StandaloneWorker => "独立 Worker（系统调度冷启动）",
        }
    }
    /// 当前真实实现形态，不夸大：--worker 仍是隐藏 GUI 同一进程，
    /// 不是无界面的最小 worker 二进制。
    pub fn implementation(&self) -> &'static str {
        match self {
            Self::TrayKeepalive => "进程内调度，关窗隐藏到托盘继续跑；退出应用即停",
            Self::StandaloneWorker => "系统调度以 --worker 隐藏拉起同一应用进程（非独立最小二进制）",
        }
    }
}

/// 连接库锁定状态：locked 时调度拿不到连接只能等待，
/// 不自动解锁、不明文存主密码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreLockState { Locked, Unlocked, Unknown }

/// Worker 运行状态记录（心跳文件形状）：worker ID/启动/最后心跳/
/// 库锁定/验证标记。cold_start_verified 与 install_verified 只能由
/// 真机安装+冷启动实测后置 true，生成计划不算验证。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerStatus {
    pub worker_id: String,
    pub mode: WorkerMode,
    pub pid: u32,
    pub started_at: i64,
    pub last_heartbeat_at: i64,
    pub store_lock: StoreLockState,
    #[serde(default)]
    pub cold_start_verified: bool,
    #[serde(default)]
    pub install_verified: bool,
    /// 明文存主密码恒为 false（结构上无此字段，展示层明示）。
    #[serde(default)]
    pub master_password_stored: bool,
}
impl WorkerStatus {
    /// 心跳新鲜度：超过 stale_after_secs 未心跳视为不在线（unknown，
    /// 不把旧记录当正在运行）。
    pub fn heartbeat_fresh(&self, now: i64, stale_after_secs: i64) -> bool {
        self.last_heartbeat_at > 0
            && now - self.last_heartbeat_at <= stale_after_secs.max(1)
            && self.last_heartbeat_at <= now + 60
    }
    /// 能否宣称无人值守冷启动可用：独立模式 + 真安装验证 + 冷启动
    /// 验证 + 心跳新鲜 + 库已解锁，缺一不可。
    pub fn unattended_ready(&self, now: i64) -> bool {
        self.mode == WorkerMode::StandaloneWorker
            && self.install_verified && self.cold_start_verified
            && self.heartbeat_fresh(now, 180)
            && self.store_lock == StoreLockState::Unlocked
            && !self.master_password_stored
    }
}

/// 生成某 OS 的完整安装计划（文件内容 + 命令），不实际执行。
pub fn install_plan(cfg: &WorkerConfig, os: WorkerOs) -> Result<InstallPlan, String> {
    let errs = cfg.validate();
    if !errs.is_empty() {
        return Err(errs.join("；"));
    }
    let plan = match os {
        WorkerOs::MacOs => {
            let path = format!("~/Library/LaunchAgents/{}.plist", cfg.label);
            InstallPlan {
                os,
                files: vec![(path.clone(), launch_agent_plist(cfg)),
                    (format!("{}/worker-config.json", cfg.workdir.trim_end_matches('/')),
                     headless_config_json(cfg))],
                install_commands: vec![
                    format!("launchctl bootout gui/$(id -u) {path} 2>/dev/null || true"),
                    format!("launchctl bootstrap gui/$(id -u) {path}"),
                    format!("launchctl enable gui/$(id -u)/{}", cfg.label),
                ],
                uninstall_commands: vec![
                    format!("launchctl bootout gui/$(id -u)/{}", cfg.label),
                    format!("rm {path}"),
                ],
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Windows => {
            let path = format!("%TEMP%\\{}.xml", cfg.label);
            InstallPlan {
                os,
                files: vec![(path.clone(), windows_task_xml(cfg)),
                    (format!("{}\\worker-config.json", cfg.workdir.trim_end_matches(['/', '\\'])),
                     headless_config_json(cfg))],
                install_commands: vec![format!(
                    "schtasks /Create /TN \"LmDesk\\{}\" /XML \"{path}\" /F",
                    cfg.label
                )],
                uninstall_commands: vec![format!(
                    "schtasks /Delete /TN \"LmDesk\\{}\" /F",
                    cfg.label
                )],
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Linux => {
            let (service, timer) = systemd_units(cfg);
            let base = format!("~/.config/systemd/user/{}", cfg.label);
            InstallPlan {
                os,
                files: vec![
                    (format!("{base}.service"), service),
                    (format!("{base}.timer"), timer),
                    (format!("{}/worker-config.json", cfg.workdir.trim_end_matches('/')),
                     headless_config_json(cfg)),
                ],
                install_commands: vec![
                    "systemctl --user daemon-reload".into(),
                    format!("systemctl --user enable --now {}.timer", cfg.label),
                ],
                uninstall_commands: vec![
                    format!("systemctl --user disable --now {}.timer", cfg.label),
                    format!("rm {base}.service {base}.timer"),
                    "systemctl --user daemon-reload".into(),
                ],
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
    };
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> WorkerConfig {
        WorkerConfig {
            label: "com.lmdesk.worker.backup".into(),
            program: "/opt/lmdesk/lm-worker".into(),
            args: vec!["run".into(), "--schedule".into(), "s1".into()],
            workdir: "/home/user/.lmdesk".into(),
            log_path: "/home/user/.lmdesk/worker.log".into(),
            schedule: WorkerSchedule::Calendar { hour: 3, minute: 30, weekday: None },
            schedule_id: "s1".into(),
        }
    }

    #[test]
    fn plist_xml_systemd_contents() {
        let plist = launch_agent_plist(&cfg());
        assert!(plist.contains("<string>com.lmdesk.worker.backup</string>"));
        assert!(plist.contains("<integer>3</integer>"));
        assert!(plist.contains("<integer>30</integer>"));
        assert!(plist.contains("/opt/lmdesk/lm-worker"));

        let xml = windows_task_xml(&cfg());
        assert!(xml.contains("CalendarTrigger"));
        assert!(xml.contains("T03:30:00"));
        assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));

        let (service, timer) = systemd_units(&cfg());
        assert!(service.contains("ExecStart=/opt/lmdesk/lm-worker run --schedule s1"));
        assert!(timer.contains("OnCalendar=*-*-* 03:30:00"));
        assert!(timer.contains("Persistent=true"));

        // 间隔型
        let mut c = cfg();
        c.schedule = WorkerSchedule::Interval { secs: 300 };
        assert!(launch_agent_plist(&c).contains("<integer>300</integer>"));
        assert!(windows_task_xml(&c).contains("PT300S"));
        assert!(systemd_units(&c).1.contains("OnUnitActiveSec=300s"));
        // 周几
        c.schedule = WorkerSchedule::Calendar { hour: 9, minute: 0, weekday: Some(1) };
        assert!(systemd_units(&c).1.contains("OnCalendar=Mon"));
        assert!(windows_task_xml(&c).contains("<Monday />"));
    }

    #[test]
    fn install_plans_and_validation() {
        for os in [WorkerOs::MacOs, WorkerOs::Windows, WorkerOs::Linux] {
            let plan = install_plan(&cfg(), os).unwrap();
            assert!(!plan.files.is_empty());
            assert!(!plan.install_commands.is_empty());
            assert!(!plan.uninstall_commands.is_empty());
            assert!(plan.disclaimer.contains("不承诺睡眠"));
        }
        let mut bad = cfg();
        bad.label = "bad label!".into();
        assert!(install_plan(&bad, WorkerOs::Linux).is_err());
        bad = cfg();
        bad.program = "relative/path".into();
        assert!(!bad.validate().is_empty());
        bad = cfg();
        bad.schedule = WorkerSchedule::Interval { secs: 1 };
        assert!(!bad.validate().is_empty());
        // R09：workdir/log_path 缺失的计划不完整，必须拒绝
        let mut incomplete = cfg(); incomplete.workdir = String::new();
        assert!(install_plan(&incomplete, WorkerOs::Linux).is_err());
        let mut incomplete = cfg(); incomplete.log_path = String::new();
        assert!(install_plan(&incomplete, WorkerOs::MacOs).is_err());
        // 参数携带主密码拒绝
        let mut secret = cfg();
        secret.args = vec!["--worker".into(), "--master-password=x".into()];
        assert!(!secret.validate().is_empty());
        // 计划含配置文件且写明 workdir/log_path
        let plan = install_plan(&cfg(), WorkerOs::Linux).unwrap();
        assert!(plan.files.iter().any(|(p, _)| p.ends_with("worker-config.json")));
        assert!(plan.files[0].1.contains("/home/user/.lmdesk"));
        assert!(plan.files[0].1.contains("worker.log"));
        // 未验证不宣称冷启动可用；心跳过期不算在线；库锁定不算就绪
        let mut st = WorkerStatus { worker_id: "w1".into(),
            mode: WorkerMode::StandaloneWorker, pid: 42, started_at: 100,
            last_heartbeat_at: 1000, store_lock: StoreLockState::Unlocked,
            cold_start_verified: false, install_verified: false,
            master_password_stored: false };
        assert!(!st.unattended_ready(1010), "未真机验证不得宣称冷启动可用");
        st.install_verified = true; st.cold_start_verified = true;
        assert!(st.unattended_ready(1010));
        assert!(!st.unattended_ready(1000 + 1000), "心跳过期不在线");
        st.store_lock = StoreLockState::Locked;
        assert!(!st.unattended_ready(1010), "库锁定调度只能等待");
        st.mode = WorkerMode::TrayKeepalive;
        st.store_lock = StoreLockState::Unlocked;
        assert!(!st.unattended_ready(1010), "托盘保活不是无人值守冷启动");
        // headless 配置不含密钥且带免责说明
        let json = headless_config_json(&cfg());
        assert!(json.contains("s1"));
        assert!(json.contains("睡眠"));
        assert!(json.contains("\"master_password_stored\":false"), "明示不存主密码且无明文值");
    }
}
