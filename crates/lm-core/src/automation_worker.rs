//! 自动化系统调度单元生成：macOS LaunchAgent plist、Windows Task
//! Scheduler XML、Linux systemd user service（+ timer）、headless
//! lm-worker 配置与安装/卸载命令计划、单元内程序路径自检。
//!
//! 两种单元形态（WorkerUnitKind）：
//! - Daemon 常驻（默认，install_plan）：系统登录后拉起
//!   `lm-worker daemon` 并保活——LaunchAgent KeepAlive、systemd
//!   user service Restart=on-failure、Windows 计划任务登录触发 +
//!   失败重启。内部调度/备份/巡检/学习都在 daemon 里跑，桌面
//!   应用关闭不影响。
//! - Oneshot 冷启动（兜底，install_plan_oneshot）：系统按
//!   Interval/Calendar 拉起 `lm-worker run --once`，跑完到期任务
//!   即退出，适合不想常驻的用户。
//!
//! 本模块只生成计划与文件内容，绝不实际执行安装/卸载；命令计划
//! 交给上层在用户确认后执行。睡眠/关机/未登录期间不承诺运行（见
//! SLEEP_DISCLAIMER），错过的计划靠运行中心 missed 判定补报。
//!
//! R09 两模式必须分清，不得混称「后台 Worker 已可用」：
//! - TrayKeepalive 托盘保活：已解锁的应用关窗留托盘，调度在进程内
//!   跑；退出整个应用即停。
//! - StandaloneWorker 独立 worker：独立 lm-worker 二进制由系统
//!   单元拉起（常驻 daemon 或 oneshot 冷启动）。安装计划可生成，
//!   但未经真机安装/冷启动验证前 install_verified /
//!   cold_start_verified 恒为 false；未授权任务不跑，连接库未
//!   解锁时不尝试解锁，绝不为此明文存主密码。
use serde::{Deserialize, Serialize};

pub const SLEEP_DISCLAIMER: &str = "注意：电脑睡眠、关机或未登录期间，系统调度不会运行自动化任务；\
    唤醒/开机后是否补跑取决于各系统的调度策略，本应用不承诺睡眠期间运行。\
    错过的计划会在运行中心标记为「错过」，可手动补跑。";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum WorkerSchedule {
    /// 每 N 秒（LaunchAgent StartInterval / systemd OnUnitActiveSec /
    /// Windows Repetition）。仅 oneshot 兜底形态使用；daemon 常驻
    /// 内部自己调度，不靠系统间隔拉起。
    Interval { secs: u64 },
    /// 每天 HH:MM（weekday: 0=周日..6=周六，None=每天）。同上，
    /// 仅 oneshot 兜底形态使用。
    Calendar { hour: u32, minute: u32, weekday: Option<u32> },
}

/// 系统单元形态：常驻 daemon（主力）或 oneshot 冷启动（兜底）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerUnitKind {
    /// 登录后拉起 `lm-worker daemon` 并由系统保活/失败重启。
    #[default]
    Daemon,
    /// 系统按计划拉起 `lm-worker run --once`，跑完即退出。
    Oneshot,
}
impl WorkerUnitKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Daemon => "常驻 daemon（登录自启 + 失败重启）",
            Self::Oneshot => "oneshot 冷启动（系统定时拉起，跑完退出）",
        }
    }
    /// 该形态下 lm-worker 的命令参数（见 daemon_args/oneshot_args）。
    pub fn command_args(&self, cfg: &WorkerConfig) -> Vec<String> {
        match self {
            Self::Daemon => daemon_args(cfg),
            Self::Oneshot => oneshot_args(cfg),
        }
    }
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
        } else if !is_absolute_program_path(&self.program) {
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

/// program 是否为绝对路径（POSIX / 开头或 Windows 盘符路径）。
pub fn is_absolute_program_path(program: &str) -> bool {
    let p = program.trim();
    p.starts_with('/') || p.contains(":\\") || p.contains(":/")
}

/// 剥掉旧形态/子命令词，保留调用方附加参数（如 --config <path>）。
/// 旧 GUI 形态的 --worker、已写死的 daemon/run/--once/status 子命令、
/// 旧版 --schedule <id>（任务引用改走 worker-config.json 的
/// schedule_id）都不进新单元，避免 daemon 收到不认识的参数起不来。
fn extra_args(cfg: &WorkerConfig) -> Vec<String> {
    let mut out = Vec::new();
    let mut iter = cfg.args.iter();
    while let Some(a) = iter.next() {
        match a.as_str() {
            "--worker" | "daemon" | "run" | "--once" | "status" => {}
            "--schedule" => {
                let _ = iter.next();
            }
            _ if a.starts_with("--schedule=") => {}
            _ => out.push(a.clone()),
        }
    }
    out
}

/// 常驻单元实际执行的 lm-worker 参数：`daemon` + 附加参数。
pub fn daemon_args(cfg: &WorkerConfig) -> Vec<String> {
    let mut args = vec!["daemon".to_string()];
    args.extend(extra_args(cfg));
    args
}

/// oneshot 兜底单元实际执行的 lm-worker 参数：`run --once` + 附加参数。
pub fn oneshot_args(cfg: &WorkerConfig) -> Vec<String> {
    let mut args = vec!["run".to_string(), "--once".to_string()];
    args.extend(extra_args(cfg));
    args
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn plist_with_args(cfg: &WorkerConfig, args: &[String], tail_xml: &str) -> String {
    let mut args_xml = format!("        <string>{}</string>\n", xml_escape(&cfg.program));
    for a in args {
        args_xml.push_str(&format!("        <string>{}</string>\n", xml_escape(a)));
    }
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
{tail_xml}</dict>
</plist>
"#,
        label = xml_escape(&cfg.label),
        workdir = xml_escape(&cfg.workdir),
        log = xml_escape(&cfg.log_path),
    )
}

/// macOS LaunchAgent plist（oneshot 兜底形态，参数原样渲染 cfg.args）：
/// StartInterval/StartCalendarInterval 定时拉起，RunAtLoad 关。
/// 文件位置 ~/Library/LaunchAgents/<label>.plist。
pub fn launch_agent_plist(cfg: &WorkerConfig) -> String {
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
    let tail = format!("{schedule_xml}    <key>RunAtLoad</key>\n    <false/>\n");
    plist_with_args(cfg, &cfg.args, &tail)
}

/// macOS LaunchAgent plist（常驻 daemon 形态）：登录加载即起
/// `lm-worker daemon`，KeepAlive 保活（崩溃/被杀自动拉起，
/// ThrottleInterval 限速防崩溃循环刷屏），不带 StartInterval/
/// StartCalendarInterval——调度在 daemon 内部跑。
pub fn launch_agent_daemon_plist(cfg: &WorkerConfig) -> String {
    let tail = "    <key>RunAtLoad</key>\n    <true/>\n    \
        <key>KeepAlive</key>\n    <true/>\n    \
        <key>ThrottleInterval</key>\n    <integer>10</integer>\n    \
        <key>ProcessType</key>\n    <string>Background</string>\n";
    plist_with_args(cfg, &daemon_args(cfg), tail)
}

fn windows_task_with(cfg: &WorkerConfig, args: &[String], trigger: &str, settings: &str) -> String {
    let arguments = args.iter().map(|a| xml_escape(a)).collect::<Vec<_>>().join(" ");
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
{settings}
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

/// Windows Task Scheduler XML（oneshot 兜底形态，参数原样渲染
/// cfg.args）：Time/Calendar 触发，schtasks /Create /XML 导入。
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
    let settings = "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n    \
        <StartWhenAvailable>true</StartWhenAvailable>\n    \
        <Enabled>true</Enabled>";
    windows_task_with(cfg, &cfg.args, &trigger, settings)
}

/// Windows Task Scheduler XML（常驻 daemon 形态）：登录触发拉起
/// `lm-worker daemon`，失败每分钟重启（RestartOnFailure）、
/// 不限运行时长（ExecutionTimeLimit PT0S）、电池供电也跑、
/// 已有实例在跑时忽略新触发（IgnoreNew 防双 daemon）。
pub fn windows_daemon_task_xml(cfg: &WorkerConfig) -> String {
    let trigger = "    <LogonTrigger>\n      <Enabled>true</Enabled>\n    </LogonTrigger>";
    let settings = "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n    \
        <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n    \
        <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n    \
        <StartWhenAvailable>true</StartWhenAvailable>\n    \
        <RestartOnFailure>\n      <Interval>PT1M</Interval>\n      <Count>999</Count>\n    </RestartOnFailure>\n    \
        <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\n    \
        <Enabled>true</Enabled>";
    windows_task_with(cfg, &daemon_args(cfg), trigger, settings)
}

fn systemd_exec_line(cfg: &WorkerConfig, args: &[String]) -> String {
    std::iter::once(cfg.program.as_str())
        .chain(args.iter().map(|s| s.as_str()))
        .map(|a| {
            if a.contains(char::is_whitespace) {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Linux systemd user service + timer（oneshot 兜底形态，参数原样
/// 渲染 cfg.args）：service Type=oneshot，timer 定时拉起。
/// 文件位置 ~/.config/systemd/user/<label>.{service,timer}。
pub fn systemd_units(cfg: &WorkerConfig) -> (String, String) {
    let exec = systemd_exec_line(cfg, &cfg.args);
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

/// Linux systemd user service（常驻 daemon 形态）：Type=simple
/// 跑 `lm-worker daemon`，Restart=on-failure 失败重启（限速防
/// 崩溃循环），WantedBy=default.target 登录自启；不需要 timer，
/// 调度在 daemon 内部跑。文件位置
/// ~/.config/systemd/user/<label>.service。
pub fn systemd_daemon_unit(cfg: &WorkerConfig) -> String {
    let exec = systemd_exec_line(cfg, &daemon_args(cfg));
    format!(
        "[Unit]\nDescription=LmDesk 自动化 worker {label}（常驻 daemon）\n\
         After=default.target\nStartLimitIntervalSec=60\nStartLimitBurst=5\n\n\
         [Service]\nType=simple\nExecStart={exec}\nWorkingDirectory={workdir}\n\
         Restart=on-failure\nRestartSec=5\nTimeoutStopSec=30\n\
         StandardOutput=append:{log}\nStandardError=append:{log}\n\n\
         [Install]\nWantedBy=default.target\n",
        label = cfg.label,
        workdir = cfg.workdir,
        log = cfg.log_path,
    )
}

/// headless lm-worker 配置（JSON）：worker 无界面运行时读取。
/// 只含任务引用与路径，不含任何密钥明文（凭据走授权包/连接库
/// 加密存储）。默认按常驻 daemon 形态写。
pub fn headless_config_json(cfg: &WorkerConfig) -> String {
    headless_config_json_with_kind(cfg, WorkerUnitKind::Daemon)
}

/// 同 headless_config_json，显式写明单元形态与实际命令参数，
/// worker 启动时可据此自检自己是被哪种形态拉起的。
pub fn headless_config_json_with_kind(cfg: &WorkerConfig, kind: WorkerUnitKind) -> String {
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
        "program": cfg.program,
        "args": kind.command_args(cfg),
        "workdir": cfg.workdir,
        "log_path": cfg.log_path,
        "schedule": schedule,
        "headless": true,
        "mode": "standalone_worker",
        "unit_kind": kind,
        "master_password_stored": false,
        "install_verified": false,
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
    /// 单元形态：daemon 常驻（默认）或 oneshot 兜底。
    #[serde(default)]
    pub kind: WorkerUnitKind,
    /// 要写入的文件 (路径, 内容)
    pub files: Vec<(String, String)>,
    /// 安装命令计划（仅计划，上层确认后执行；本模块不执行）
    pub install_commands: Vec<String>,
    pub uninstall_commands: Vec<String>,
    pub disclaimer: String,
}

/// 卸载计划：要删的文件 + 卸载命令（仅计划，上层确认后执行）。
/// 命令尽量幂等（单元不存在也不报错），重复卸载/半装状态都能清。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UninstallPlan {
    pub os: WorkerOs,
    /// 覆盖的单元形态；None = daemon 与 oneshot 一并清（默认）。
    #[serde(default)]
    pub kind: Option<WorkerUnitKind>,
    /// 要删除的文件路径（单元文件 + worker-config.json）
    pub files_to_remove: Vec<String>,
    pub commands: Vec<String>,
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
    /// 当前真实实现形态，不夸大：独立形态是 lm-worker 二进制由
    /// 系统单元拉起（daemon 常驻或 oneshot），但真机安装/冷启动
    /// 未验证前不宣称可用（见 WorkerStatus::unattended_ready）。
    pub fn implementation(&self) -> &'static str {
        match self {
            Self::TrayKeepalive => "进程内调度，关窗隐藏到托盘继续跑；退出应用即停",
            Self::StandaloneWorker => {
                "独立 lm-worker 二进制由系统单元拉起（daemon 常驻保活或 oneshot 冷启动），桌面应用关闭后仍跑已授权任务"
            }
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

fn worker_config_path(cfg: &WorkerConfig, os: WorkerOs) -> String {
    match os {
        WorkerOs::Windows => format!(
            "{}\\worker-config.json",
            cfg.workdir.trim_end_matches(['/', '\\'])
        ),
        _ => format!("{}/worker-config.json", cfg.workdir.trim_end_matches('/')),
    }
}

/// 生成某 OS 的常驻 daemon 安装计划（默认形态），不实际执行。
/// 单元拉起 `lm-worker daemon` 并保活/失败重启；oneshot 兜底
/// 见 install_plan_oneshot。
pub fn install_plan(cfg: &WorkerConfig, os: WorkerOs) -> Result<InstallPlan, String> {
    install_plan_with_kind(cfg, os, WorkerUnitKind::Daemon)
}

/// 生成某 OS 的 oneshot 冷启动安装计划（兜底形态），不实际执行。
/// 系统按 cfg.schedule 拉起 `lm-worker run --once`，跑完退出。
pub fn install_plan_oneshot(cfg: &WorkerConfig, os: WorkerOs) -> Result<InstallPlan, String> {
    install_plan_with_kind(cfg, os, WorkerUnitKind::Oneshot)
}

/// 生成某 OS 指定形态的完整安装计划（文件内容 + 命令），不实际执行。
/// 切换形态时安装命令会先停掉另一种形态的单元，避免 daemon 与
/// timer 双跑（队列领取防重是第二道防线）。
pub fn install_plan_with_kind(
    cfg: &WorkerConfig,
    os: WorkerOs,
    kind: WorkerUnitKind,
) -> Result<InstallPlan, String> {
    let errs = cfg.validate();
    if !errs.is_empty() {
        return Err(errs.join("；"));
    }
    // oneshot 单元渲染规范化后的 run --once 参数，不原样透传旧参数
    let mut oneshot_cfg = cfg.clone();
    oneshot_cfg.args = oneshot_args(cfg);
    let config_file = (
        worker_config_path(cfg, os),
        headless_config_json_with_kind(cfg, kind),
    );
    let plan = match os {
        WorkerOs::MacOs => {
            let path = format!("~/Library/LaunchAgents/{}.plist", cfg.label);
            let unit = match kind {
                WorkerUnitKind::Daemon => launch_agent_daemon_plist(cfg),
                WorkerUnitKind::Oneshot => launch_agent_plist(&oneshot_cfg),
            };
            let mut install_commands = vec![
                format!("launchctl bootout gui/$(id -u) {path} 2>/dev/null || true"),
                format!("launchctl bootstrap gui/$(id -u) {path}"),
                format!("launchctl enable gui/$(id -u)/{}", cfg.label),
            ];
            if kind == WorkerUnitKind::Daemon {
                // 常驻形态装完立即拉起，不等下次登录
                install_commands.push(format!(
                    "launchctl kickstart -k gui/$(id -u)/{}",
                    cfg.label
                ));
            }
            InstallPlan {
                os,
                kind,
                files: vec![(path, unit), config_file],
                install_commands,
                uninstall_commands: uninstall_plan_with_kind(cfg, os, Some(kind))
                    .map(|p| p.commands)
                    .unwrap_or_default(),
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Windows => {
            let path = format!("%TEMP%\\{}.xml", cfg.label);
            let unit = match kind {
                WorkerUnitKind::Daemon => windows_daemon_task_xml(cfg),
                WorkerUnitKind::Oneshot => windows_task_xml(&oneshot_cfg),
            };
            let mut install_commands = vec![format!(
                "schtasks /Create /TN \"LmDesk\\{}\" /XML \"{path}\" /F",
                cfg.label
            )];
            if kind == WorkerUnitKind::Daemon {
                // 常驻形态装完立即启动，不等下次登录触发
                install_commands.push(format!(
                    "schtasks /Run /TN \"LmDesk\\{}\"",
                    cfg.label
                ));
            }
            InstallPlan {
                os,
                kind,
                files: vec![(path, unit), config_file],
                install_commands,
                uninstall_commands: uninstall_plan_with_kind(cfg, os, Some(kind))
                    .map(|p| p.commands)
                    .unwrap_or_default(),
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Linux => {
            let base = format!("~/.config/systemd/user/{}", cfg.label);
            let (files, install_commands) = match kind {
                WorkerUnitKind::Daemon => (
                    vec![
                        (format!("{base}.service"), systemd_daemon_unit(cfg)),
                        config_file,
                    ],
                    vec![
                        // 先停 oneshot timer，防与常驻 daemon 双跑
                        format!(
                            "systemctl --user disable --now {}.timer 2>/dev/null || true",
                            cfg.label
                        ),
                        "systemctl --user daemon-reload".into(),
                        format!("systemctl --user enable --now {}.service", cfg.label),
                    ],
                ),
                WorkerUnitKind::Oneshot => {
                    let (service, timer) = systemd_units(&oneshot_cfg);
                    (
                        vec![
                            (format!("{base}.service"), service),
                            (format!("{base}.timer"), timer),
                            config_file,
                        ],
                        vec![
                            "systemctl --user daemon-reload".into(),
                            // 先停常驻 daemon，防与 timer 双跑
                            format!(
                                "systemctl --user stop {}.service 2>/dev/null || true",
                                cfg.label
                            ),
                            format!("systemctl --user enable --now {}.timer", cfg.label),
                        ],
                    )
                }
            };
            InstallPlan {
                os,
                kind,
                files,
                install_commands,
                uninstall_commands: uninstall_plan_with_kind(cfg, os, Some(kind))
                    .map(|p| p.commands)
                    .unwrap_or_default(),
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
    };
    Ok(plan)
}

/// 生成某 OS 的卸载计划（daemon 与 oneshot 单元一并清），不实际执行。
/// 卸载干净移除系统单元与 worker-config.json；授权包的删除由上层
/// 在同一确认流程里做（本模块不持有授权包路径）。
pub fn uninstall_plan(cfg: &WorkerConfig, os: WorkerOs) -> Result<UninstallPlan, String> {
    uninstall_plan_with_kind(cfg, os, None)
}

/// 生成某 OS 指定形态的卸载计划；kind=None 时两种形态一并清。
/// 命令幂等：单元不存在/未加载时不报错，半装状态也能清干净。
pub fn uninstall_plan_with_kind(
    cfg: &WorkerConfig,
    os: WorkerOs,
    kind: Option<WorkerUnitKind>,
) -> Result<UninstallPlan, String> {
    let errs = cfg.validate();
    if !errs.is_empty() {
        return Err(errs.join("；"));
    }
    let config_path = worker_config_path(cfg, os);
    let plan = match os {
        WorkerOs::MacOs => {
            let path = format!("~/Library/LaunchAgents/{}.plist", cfg.label);
            UninstallPlan {
                os,
                kind,
                files_to_remove: vec![path.clone(), config_path.clone()],
                commands: vec![
                    format!(
                        "launchctl bootout gui/$(id -u)/{} 2>/dev/null || true",
                        cfg.label
                    ),
                    format!("rm -f {path}"),
                    format!("rm -f {config_path}"),
                ],
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Windows => {
            let path = format!("%TEMP%\\{}.xml", cfg.label);
            UninstallPlan {
                os,
                kind,
                files_to_remove: vec![path.clone(), config_path.clone()],
                commands: vec![
                    // 先停正在跑的 daemon，再删计划任务
                    format!("schtasks /End /TN \"LmDesk\\{}\" 2>nul", cfg.label),
                    format!("schtasks /Delete /TN \"LmDesk\\{}\" /F", cfg.label),
                    format!("del /F /Q \"{path}\" 2>nul"),
                    format!("del /F /Q \"{config_path}\" 2>nul"),
                ],
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
        WorkerOs::Linux => {
            let base = format!("~/.config/systemd/user/{}", cfg.label);
            let (mut files_to_remove, mut commands) = match kind {
                Some(WorkerUnitKind::Daemon) => (
                    vec![format!("{base}.service")],
                    vec![format!(
                        "systemctl --user disable --now {}.service 2>/dev/null || true",
                        cfg.label
                    )],
                ),
                Some(WorkerUnitKind::Oneshot) => (
                    vec![format!("{base}.service"), format!("{base}.timer")],
                    vec![
                        format!(
                            "systemctl --user disable --now {}.timer 2>/dev/null || true",
                            cfg.label
                        ),
                        format!(
                            "systemctl --user stop {}.service 2>/dev/null || true",
                            cfg.label
                        ),
                    ],
                ),
                None => (
                    vec![format!("{base}.service"), format!("{base}.timer")],
                    vec![
                        format!(
                            "systemctl --user disable --now {}.timer 2>/dev/null || true",
                            cfg.label
                        ),
                        format!(
                            "systemctl --user disable --now {}.service 2>/dev/null || true",
                            cfg.label
                        ),
                    ],
                ),
            };
            files_to_remove.push(config_path.clone());
            commands.push(format!(
                "rm -f {}",
                files_to_remove.join(" ")
            ));
            commands.push("systemctl --user daemon-reload".into());
            commands.push(format!(
                "systemctl --user reset-failed {}.service 2>/dev/null || true",
                cfg.label
            ));
            UninstallPlan {
                os,
                kind,
                files_to_remove,
                commands,
                disclaimer: SLEEP_DISCLAIMER.into(),
            }
        }
    };
    Ok(plan)
}

/// 程序路径自检结果：应用更新/移动后系统单元里写死的 program
/// 路径可能失效，启动时与安装后回读都应跑一遍自检，失效提示
/// 重装而不是让系统调度静默失败。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramPathCheck {
    /// 被检的程序路径（单元内写死的或配置里的）
    pub program: String,
    /// 期望的当前 lm-worker 路径（check_unit_program_path 时填）
    #[serde(default)]
    pub expected_program: Option<String>,
    pub is_absolute: bool,
    /// 路径是否存在（由调用方注入判定，纯函数不碰文件系统）
    pub exists: bool,
    /// 与期望路径是否一致；无期望路径时为 true
    pub matches_expected: bool,
    /// 全部通过才为 true
    pub ok: bool,
    pub issues: Vec<String>,
    /// 不通过时的修复动作提示（重装单元等），通过时为空
    pub repair_hint: String,
}

fn path_check(
    program: &str,
    expected_program: Option<&str>,
    exists: bool,
) -> ProgramPathCheck {
    let is_absolute = is_absolute_program_path(program);
    let matches_expected = expected_program.map(|e| e == program).unwrap_or(true);
    let mut issues = Vec::new();
    if program.trim().is_empty() {
        issues.push("程序路径为空，单元无法拉起 lm-worker".into());
    } else if !is_absolute {
        issues.push(format!("程序路径不是绝对路径：{program}"));
    }
    if !program.trim().is_empty() && !exists {
        issues.push(format!(
            "程序路径不存在：{program}（应用更新/移动后单元可能指向旧位置）"
        ));
    }
    if !matches_expected {
        issues.push(format!(
            "单元内程序路径与当前 lm-worker 不一致：单元写的是 {program}，当前是 {}",
            expected_program.unwrap_or_default()
        ));
    }
    let ok = issues.is_empty();
    ProgramPathCheck {
        program: program.to_string(),
        expected_program: expected_program.map(|e| e.to_string()),
        is_absolute,
        exists,
        matches_expected,
        ok,
        issues,
        repair_hint: if ok {
            String::new()
        } else {
            "重新安装 Worker 单元（install_plan 生成新计划后确认执行），或先卸载旧单元再装".into()
        },
    }
}

/// 自检一个程序路径：绝对路径 + 存在。exists 由调用方注入
/// （真机传文件系统判定，单测传假判定），本函数不碰文件系统。
pub fn check_program_path(program: &str, exists: impl Fn(&str) -> bool) -> ProgramPathCheck {
    path_check(program, None, exists(program))
}

/// check_program_path 的文件系统版：直接 stat 路径是否存在。
pub fn check_program_path_fs(program: &str) -> ProgramPathCheck {
    check_program_path(program, |p| std::path::Path::new(p).is_file())
}

/// 从已安装单元文件内容里提取写死的 program 路径：
/// macOS 取 ProgramArguments 第一个 string，Windows 取
/// <Command>，Linux 取 ExecStart 第一个词（去引号）。
/// 提取不到返回 None（单元损坏或不是本应用生成的）。
pub fn extract_unit_program(content: &str, os: WorkerOs) -> Option<String> {
    match os {
        WorkerOs::MacOs => {
            let after_key = content.split("<key>ProgramArguments</key>").nth(1)?;
            let start = after_key.find("<string>")? + "<string>".len();
            let end = after_key[start..].find("</string>")? + start;
            Some(xml_unescape(after_key[start..end].trim()))
        }
        WorkerOs::Windows => {
            let start = content.find("<Command>")? + "<Command>".len();
            let end = content[start..].find("</Command>")? + start;
            Some(xml_unescape(content[start..end].trim()))
        }
        WorkerOs::Linux => {
            let line = content.lines().find(|l| l.trim_start().starts_with("ExecStart="))?;
            let rest = line.trim_start().strip_prefix("ExecStart=")?.trim();
            // systemd 允许 ExecStart 前缀字符（-/@/+/!），跳过
            let rest = rest.trim_start_matches(['-', '@', '+', '!', ':']);
            if let Some(quoted) = rest.strip_prefix('"') {
                let end = quoted.find('"')?;
                Some(quoted[..end].replace("\\\"", "\""))
            } else {
                rest.split_whitespace().next().map(|s| s.to_string())
            }
        }
    }
}

/// 自检已安装单元：提取单元内 program 路径，校验绝对/存在/
/// 与当前 lm-worker 路径一致。应用更新整包替换后跑这个，
/// 不通过就提示重装单元（repair_hint）。
pub fn check_unit_program_path(
    unit_content: &str,
    os: WorkerOs,
    expected_program: &str,
    exists: impl Fn(&str) -> bool,
) -> ProgramPathCheck {
    match extract_unit_program(unit_content, os) {
        Some(program) => {
            let found = exists(&program);
            path_check(&program, Some(expected_program), found)
        }
        None => ProgramPathCheck {
            program: String::new(),
            expected_program: Some(expected_program.to_string()),
            is_absolute: false,
            exists: false,
            matches_expected: false,
            ok: false,
            issues: vec!["单元内容里提取不到程序路径，单元可能已损坏或不是 LmDesk 生成的".into()],
            repair_hint: "重新安装 Worker 单元（install_plan 生成新计划后确认执行）".into(),
        },
    }
}

/// 自检一份安装计划：cfg.program 本身合法存在，且计划里每个
/// 单元文件写死的路径都与 cfg.program 一致（防生成器漂移）。
pub fn check_install_plan_paths(
    plan: &InstallPlan,
    cfg: &WorkerConfig,
    exists: impl Fn(&str) -> bool,
) -> ProgramPathCheck {
    let mut check = path_check(&cfg.program, None, exists(&cfg.program));
    for (path, content) in &plan.files {
        if path.ends_with("worker-config.json") {
            continue;
        }
        if let Some(program) = extract_unit_program(content, plan.os) {
            if program != cfg.program {
                check.matches_expected = false;
                check.issues.push(format!(
                    "计划文件 {path} 内程序路径 {program} 与配置 {} 不一致",
                    cfg.program
                ));
            }
        }
    }
    check.ok = check.issues.is_empty();
    if !check.ok && check.repair_hint.is_empty() {
        check.repair_hint = "重新生成并安装 Worker 单元".into();
    }
    check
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
    fn daemon_units_keepalive_restart() {
        // macOS：KeepAlive + RunAtLoad，跑 daemon，不带定时拉起
        let plist = launch_agent_daemon_plist(&cfg());
        assert!(plist.contains("<key>KeepAlive</key>\n    <true/>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(plist.contains("<string>daemon</string>"));
        assert!(!plist.contains("StartInterval"));
        assert!(!plist.contains("StartCalendarInterval"));
        assert!(!plist.contains("--schedule"), "旧 --schedule 参数不进 daemon 单元");

        // Windows：登录触发 + 失败重启 + 不限时长，跑 daemon
        let xml = windows_daemon_task_xml(&cfg());
        assert!(xml.contains("<LogonTrigger>"));
        assert!(xml.contains("<RestartOnFailure>"));
        assert!(xml.contains("<Interval>PT1M</Interval>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<Arguments>daemon</Arguments>"));
        assert!(!xml.contains("CalendarTrigger"));

        // Linux：Type=simple + Restart=on-failure + 登录自启，无 timer
        let service = systemd_daemon_unit(&cfg());
        assert!(service.contains("Type=simple"));
        assert!(service.contains("ExecStart=/opt/lmdesk/lm-worker daemon"));
        assert!(service.contains("Restart=on-failure"));
        assert!(service.contains("WantedBy=default.target"));
        assert!(!service.contains("OnCalendar"));

        // 参数规范化：旧 --worker/子命令剥掉，附加参数保留
        let mut legacy = cfg();
        legacy.args = vec!["--worker".into()];
        assert_eq!(daemon_args(&legacy), vec!["daemon"]);
        assert_eq!(oneshot_args(&legacy), vec!["run", "--once"]);
        legacy.args = vec!["--config".into(), "/tmp/w.json".into()];
        assert_eq!(daemon_args(&legacy), vec!["daemon", "--config", "/tmp/w.json"]);
        assert_eq!(
            WorkerUnitKind::Oneshot.command_args(&cfg()),
            vec!["run", "--once"]
        );
    }

    #[test]
    fn install_plans_and_validation() {
        for os in [WorkerOs::MacOs, WorkerOs::Windows, WorkerOs::Linux] {
            let plan = install_plan(&cfg(), os).unwrap();
            assert_eq!(plan.kind, WorkerUnitKind::Daemon, "默认常驻 daemon");
            assert!(!plan.files.is_empty());
            assert!(!plan.install_commands.is_empty());
            assert!(!plan.uninstall_commands.is_empty());
            assert!(plan.disclaimer.contains("不承诺睡眠"));
            // oneshot 兜底同样可生成
            let oneshot = install_plan_oneshot(&cfg(), os).unwrap();
            assert_eq!(oneshot.kind, WorkerUnitKind::Oneshot);
            assert!(oneshot.files.iter().any(|(_, c)| c.contains("run")
                && c.contains("--once")), "oneshot 单元跑 run --once: {os:?}");
        }
        // daemon 安装命令：装完立即拉起；Linux 先停 timer 防双跑
        let mac = install_plan(&cfg(), WorkerOs::MacOs).unwrap();
        assert!(mac.install_commands.iter().any(|c| c.contains("kickstart")));
        assert!(mac.files[0].1.contains("KeepAlive"));
        let win = install_plan(&cfg(), WorkerOs::Windows).unwrap();
        assert!(win.install_commands.iter().any(|c| c.contains("schtasks /Run")));
        assert!(win.files[0].1.contains("LogonTrigger"));
        let linux = install_plan(&cfg(), WorkerOs::Linux).unwrap();
        assert!(linux.install_commands.iter()
            .any(|c| c.contains("disable --now") && c.contains(".timer")));
        assert!(linux.install_commands.iter()
            .any(|c| c.contains("enable --now") && c.contains(".service")));
        assert_eq!(linux.files.len(), 2, "daemon 形态无 timer 文件");
        let linux_oneshot = install_plan_oneshot(&cfg(), WorkerOs::Linux).unwrap();
        assert_eq!(linux_oneshot.files.len(), 3, "oneshot 形态含 timer");
        assert!(linux_oneshot.files[1].1.contains("OnCalendar"));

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
        // headless 配置不含密钥且带免责说明与单元形态
        let json = headless_config_json(&cfg());
        assert!(json.contains("s1"));
        assert!(json.contains("睡眠"));
        assert!(json.contains("\"master_password_stored\":false"), "明示不存主密码且无明文值");
        assert!(json.contains("\"unit_kind\":\"daemon\""));
        assert!(json.contains("\"install_verified\":false"));
        let json = headless_config_json_with_kind(&cfg(), WorkerUnitKind::Oneshot);
        assert!(json.contains("\"unit_kind\":\"oneshot\""));
        assert!(json.contains("\"--once\""));
    }

    #[test]
    fn uninstall_plans_clean_both_kinds() {
        for os in [WorkerOs::MacOs, WorkerOs::Windows, WorkerOs::Linux] {
            let plan = uninstall_plan(&cfg(), os).unwrap();
            assert_eq!(plan.kind, None, "默认两种形态一并清");
            assert!(!plan.commands.is_empty());
            assert!(plan.files_to_remove.iter()
                .any(|p| p.ends_with("worker-config.json")));
            assert!(plan.disclaimer.contains("不承诺睡眠"));
        }
        let mac = uninstall_plan(&cfg(), WorkerOs::MacOs).unwrap();
        assert!(mac.commands.iter().any(|c| c.contains("bootout")));
        assert!(mac.commands.iter().any(|c| c.contains("rm -f")
            && c.contains("LaunchAgents")));
        let win = uninstall_plan(&cfg(), WorkerOs::Windows).unwrap();
        assert!(win.commands.iter().any(|c| c.contains("schtasks /End")));
        assert!(win.commands.iter().any(|c| c.contains("schtasks /Delete")));
        let linux = uninstall_plan(&cfg(), WorkerOs::Linux).unwrap();
        assert!(linux.files_to_remove.iter().any(|p| p.ends_with(".service")));
        assert!(linux.files_to_remove.iter().any(|p| p.ends_with(".timer")),
            "默认卸载连 oneshot timer 一并清");
        assert!(linux.commands.iter().any(|c| c.contains("daemon-reload")));
        // 指定 daemon 形态时不碰 timer
        let daemon_only = uninstall_plan_with_kind(
            &cfg(), WorkerOs::Linux, Some(WorkerUnitKind::Daemon)).unwrap();
        assert!(!daemon_only.files_to_remove.iter().any(|p| p.ends_with(".timer")));
        // 安装计划内嵌的卸载命令与 uninstall_plan 同源
        let install = install_plan(&cfg(), WorkerOs::Linux).unwrap();
        assert_eq!(install.uninstall_commands, daemon_only.commands);
        // 不合法配置拒绝生成卸载计划
        let mut bad = cfg();
        bad.label = "bad label!".into();
        assert!(uninstall_plan(&bad, WorkerOs::MacOs).is_err());
    }

    #[test]
    fn program_path_self_check() {
        // 正常：绝对路径且存在
        let ok = check_program_path("/opt/lmdesk/lm-worker", |_| true);
        assert!(ok.ok && ok.is_absolute && ok.exists && ok.repair_hint.is_empty());
        // 更新后旧路径失效
        let stale = check_program_path("/old/LmDesk.app/lm-worker", |_| false);
        assert!(!stale.ok && !stale.exists);
        assert!(stale.issues.iter().any(|i| i.contains("不存在")));
        assert!(stale.repair_hint.contains("重新安装"));
        // 相对路径/空路径
        assert!(!check_program_path("lm-worker", |_| true).ok);
        assert!(!check_program_path("", |_| true).ok);
        assert!(is_absolute_program_path("C:\\Program Files\\LmDesk\\lm-worker.exe"));
        assert!(!is_absolute_program_path("bin/lm-worker"));

        // 从三平台单元内容提取 program 并自检
        let mac_unit = launch_agent_daemon_plist(&cfg());
        assert_eq!(
            extract_unit_program(&mac_unit, WorkerOs::MacOs).as_deref(),
            Some("/opt/lmdesk/lm-worker")
        );
        let win_unit = windows_daemon_task_xml(&cfg());
        assert_eq!(
            extract_unit_program(&win_unit, WorkerOs::Windows).as_deref(),
            Some("/opt/lmdesk/lm-worker")
        );
        let linux_unit = systemd_daemon_unit(&cfg());
        assert_eq!(
            extract_unit_program(&linux_unit, WorkerOs::Linux).as_deref(),
            Some("/opt/lmdesk/lm-worker")
        );
        // 带空格路径的 systemd ExecStart 引号形式
        let mut spaced = cfg();
        spaced.program = "/opt/my apps/lm-worker".into();
        assert_eq!(
            extract_unit_program(&systemd_daemon_unit(&spaced), WorkerOs::Linux).as_deref(),
            Some("/opt/my apps/lm-worker")
        );

        // 单元路径与当前不一致（更新后指向新位置）→ 不通过并提示重装
        let moved = check_unit_program_path(
            &mac_unit, WorkerOs::MacOs, "/new/lm-worker", |_| true);
        assert!(!moved.ok && !moved.matches_expected);
        assert!(moved.repair_hint.contains("重新安装"));
        // 一致且存在 → 通过；一致但文件没了 → 不通过
        assert!(check_unit_program_path(
            &linux_unit, WorkerOs::Linux, "/opt/lmdesk/lm-worker", |_| true).ok);
        assert!(!check_unit_program_path(
            &linux_unit, WorkerOs::Linux, "/opt/lmdesk/lm-worker", |_| false).ok);
        // 单元损坏提取不到路径
        let broken = check_unit_program_path(
            "not a unit", WorkerOs::Linux, "/opt/lmdesk/lm-worker", |_| true);
        assert!(!broken.ok);
        assert!(extract_unit_program("not a unit", WorkerOs::MacOs).is_none());

        // 整份安装计划自检：生成器写死的路径与配置一致
        for os in [WorkerOs::MacOs, WorkerOs::Windows, WorkerOs::Linux] {
            let plan = install_plan(&cfg(), os).unwrap();
            assert!(check_install_plan_paths(&plan, &cfg(), |_| true).ok, "{os:?}");
            assert!(!check_install_plan_paths(&plan, &cfg(), |_| false).ok,
                "program 不存在时计划自检不通过: {os:?}");
        }
    }
}
