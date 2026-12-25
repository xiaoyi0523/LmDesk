//! 参数解析与帮助文案（审计 C12）：严格校验、多词文本拼接、
//! --json/--id/--timeout/--stdin、每子命令 --help、argv0 别名。
use super::{CliError, EXIT_USAGE};
use std::time::Duration;

// ---------- 参数解析（C12 严格校验） ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub cmd: String,
    pub json: bool,
    pub timeout: Option<Duration>,
    pub id: Option<String>,
    pub stdin: bool,
    pub positional: Vec<String>,
    /// Some(cmd) 表示只打印该子命令帮助（cmd 为空串表示总帮助）。
    pub help_for: Option<String>,
}

pub(crate) const COMMANDS: &[&str] = &[
    "list", "open", "claim", "prefill", "send", "release", "status", "doctor",
    "diagnose", "version", "help",
];

pub(crate) fn usage_err(msg: impl Into<String>) -> CliError {
    CliError::new(EXIT_USAGE, "usage", msg)
}

/// 解析参数（不含 argv0）。未知选项、多余/缺失参数一律用法错误。
pub fn parse_args(args: &[String]) -> Result<Parsed, CliError> {
    let mut parsed = Parsed {
        cmd: String::new(),
        json: false,
        timeout: None,
        id: None,
        stdin: false,
        positional: Vec::new(),
        help_for: None,
    };
    let mut i = 0;
    let mut only_positional = false;
    while i < args.len() {
        let a = &args[i];
        if only_positional {
            parsed.positional.push(a.clone());
            i += 1;
            continue;
        }
        match a.as_str() {
            "--" => only_positional = true,
            "--json" => parsed.json = true,
            "--stdin" => parsed.stdin = true,
            "-h" | "--help" => {
                parsed.help_for = Some(parsed.cmd.clone());
                return Ok(parsed);
            }
            "-V" | "--version" if parsed.cmd.is_empty() => parsed.cmd = "version".into(),
            "--timeout" | "--id" => {
                let Some(v) = args.get(i + 1) else {
                    return Err(usage_err(format!("选项 {a} 缺少参数值")));
                };
                set_option(&mut parsed, a, v)?;
                i += 1;
            }
            _ if a.starts_with("--timeout=") => {
                set_option(&mut parsed, "--timeout", &a["--timeout=".len()..])?
            }
            _ if a.starts_with("--id=") => set_option(&mut parsed, "--id", &a["--id=".len()..])?,
            _ if a.starts_with('-') && a.len() > 1 && !parsed.positional.is_empty() => {
                // 目标已定后的 - 开头词视为文本的一部分（send 多词拼接）
                parsed.positional.push(a.clone());
            }
            _ if a.starts_with('-') && a.len() > 1 => {
                return Err(usage_err(format!("未知选项：{a}")));
            }
            _ => {
                if parsed.cmd.is_empty() {
                    parsed.cmd = a.clone();
                } else {
                    parsed.positional.push(a.clone());
                }
            }
        }
        i += 1;
    }
    if parsed.cmd.is_empty() {
        parsed.cmd = "help".into();
        return Ok(parsed);
    }
    if !COMMANDS.contains(&parsed.cmd.as_str()) {
        return Err(usage_err(format!("未知命令：{}", parsed.cmd)));
    }
    validate(&parsed)?;
    Ok(parsed)
}

fn set_option(parsed: &mut Parsed, name: &str, value: &str) -> Result<(), CliError> {
    match name {
        "--timeout" => {
            let secs: f64 = value
                .parse()
                .map_err(|_| usage_err(format!("--timeout 需为秒数，收到：{value}")))?;
            if !(secs > 0.0 && secs <= 600.0) {
                return Err(usage_err("--timeout 需在 0 到 600 秒之间"));
            }
            parsed.timeout = Some(Duration::from_secs_f64(secs));
        }
        "--id" => {
            if value.trim().is_empty() {
                return Err(usage_err("--id 不能为空"));
            }
            parsed.id = Some(value.to_string());
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn validate(p: &Parsed) -> Result<(), CliError> {
    let n = p.positional.len();
    let no_id_stdin = |p: &Parsed| -> Result<(), CliError> {
        if p.id.is_some() {
            return Err(usage_err(format!("{} 不接受 --id", p.cmd)));
        }
        if p.stdin {
            return Err(usage_err(format!("{} 不接受 --stdin", p.cmd)));
        }
        Ok(())
    };
    match p.cmd.as_str() {
        "list" | "status" | "doctor" | "version" | "help" => {
            no_id_stdin(p)?;
            if p.cmd == "help" && n == 1 {
                if !COMMANDS.contains(&p.positional[0].as_str()) {
                    return Err(usage_err(format!("未知命令：{}", p.positional[0])));
                }
                return Ok(());
            }
            if n > 0 {
                return Err(usage_err(format!(
                    "{} 不接受参数：{}",
                    p.cmd,
                    p.positional.join(" ")
                )));
            }
        }
        "diagnose" => {
            if p.stdin {
                return Err(usage_err("diagnose 不接受 --stdin"));
            }
            match (p.id.is_some(), n) {
                (true, 0) | (false, 0) | (false, 1) => {}
                (true, _) => {
                    return Err(usage_err("diagnose 已用 --id 指定连接，不要再给连接名"))
                }
                _ => {
                    return Err(usage_err(format!(
                        "diagnose 只接受一个连接名，多余参数：{}",
                        p.positional[1..].join(" ")
                    )))
                }
            }
        }
        "open" | "claim" | "release" => {
            if p.stdin {
                return Err(usage_err(format!("{} 不接受 --stdin", p.cmd)));
            }
            match (p.id.is_some(), n) {
                (true, 0) | (false, 1) => {}
                (true, _) => {
                    return Err(usage_err(format!(
                        "{} 已用 --id 指定连接，不要再给连接名",
                        p.cmd
                    )))
                }
                (false, 0) => {
                    return Err(usage_err(format!(
                        "{} 缺少连接名（或用 --id 指定 asset_id）",
                        p.cmd
                    )))
                }
                (false, _) => {
                    return Err(usage_err(format!(
                        "{} 只接受一个连接名，多余参数：{}",
                        p.cmd,
                        p.positional[1..].join(" ")
                    )))
                }
            }
            if n == 1 && p.positional[0].trim().is_empty() {
                return Err(usage_err("连接名不能为空"));
            }
        }
        "send" | "prefill" => {
            let text_words = if p.id.is_some() { n } else { n.saturating_sub(1) };
            if p.id.is_none() && n == 0 {
                return Err(usage_err(format!(
                    "{} 缺少连接名（或用 --id 指定 asset_id）",
                    p.cmd
                )));
            }
            if p.stdin && text_words > 0 {
                return Err(usage_err("--stdin 与文本参数不能同时使用"));
            }
            if !p.stdin && text_words == 0 {
                return Err(usage_err(format!(
                    "{} 缺少要预填的文本（多词文本会全部拼接，或用 --stdin）",
                    p.cmd
                )));
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

// ---------- 帮助（命令名用 argv0 实际别名） ----------

pub fn help_text(prog: &str) -> String {
    format!(
        "LmDesk CLI\n用法：\n  {prog} list [--json]                 列出连接（ID/名称/类型/主机/认领状态）\n  {prog} open <连接名>|--id <ID>       在应用中打开连接\n  {prog} claim <连接名>|--id <ID>      认领连接会话（需在设置中允许；认领后应用内只读镜像）\n  {prog} prefill <连接名> <文本…>      向已认领会话预填文本（只填入终端，不自动回车，需在应用内核对后回车）\n  {prog} send <连接名> <文本…>         prefill 的别名，同样只预填不回车\n  {prog} release <连接名>|--id <ID>    释放认领，应用恢复控制\n  {prog} status [--json]               查看应用与 CLI 状态（未解锁也可查）\n  {prog} doctor [--json]               本地离线诊断（不依赖应用运行）\n  {prog} diagnose [连接名]|--id <ID> [--json]  结构化诊断计划 JSON（只读，不执行步骤；应用未运行时退化本地计划）\n  {prog} version                       版本\n  {prog} help [子命令]                 帮助\n通用选项：--json 机器可读输出（stdout 纯 JSON，诊断走 stderr）；--timeout <秒> 等待回执超时（status 默认 3 秒，其余默认 8 秒）；--id <asset_id> 按 ID 精确指定连接；--stdin 从标准输入读预填文本\n退出码：0 成功，2 用法错误，3 连接失败（未运行/token 失效/目录不对/无响应），4 被应用拒绝\n"
    )
}

pub fn subcommand_help(prog: &str, cmd: &str) -> String {
    match cmd {
        "list" => format!("用法：{prog} list [--json] [--timeout <秒>]\n列出连接，含 ID 列；同名连接用 --id 消歧。\n"),
        "open" => format!("用法：{prog} open <连接名> [--json] [--timeout <秒>]\n       {prog} open --id <asset_id>\n在应用中打开连接，等待前端回执。\n"),
        "claim" => format!("用法：{prog} claim <连接名> [--json] [--timeout <秒>]\n       {prog} claim --id <asset_id>\n认领连接会话（需设置允许）；lease 保存到数据目录 cli/leases/，prefill/release 自动带上。\n"),
        "prefill" | "send" => format!("用法：{prog} {cmd} <连接名> <文本…> [--json] [--timeout <秒>]\n       {prog} {cmd} --id <asset_id> <文本…>\n       {prog} {cmd} <连接名> --stdin\n向已认领会话预填文本：只填入终端，不自动回车；多词文本全部拼接。send 是 prefill 的别名。\n"),
        "release" => format!("用法：{prog} release <连接名> [--json] [--timeout <秒>]\n       {prog} release --id <asset_id>\n释放认领并删除本地 lease 文件。\n"),
        "status" => format!("用法：{prog} status [--json] [--timeout <秒>]\n查看应用版本、锁定状态、认领开关与前端就绪状态；未解锁也可查，默认超时 3 秒。\n"),
        "doctor" => format!("用法：{prog} doctor [--json]\n本地离线诊断：版本、数据目录解析、token 文件与权限、IPC 目录可写、服务心跳、协议版本。不依赖应用运行。\n"),
        "diagnose" => format!("用法：{prog} diagnose [连接名] [--json] [--timeout <秒>]\n       {prog} diagnose --id <asset_id> [--json]\n经 IPC 组装结构化诊断计划 JSON（连接/认领/待审批/近24小时失败/计划步骤），只读不执行；应用未运行时退化为本地计划并在 unknowns 说明。\n"),
        "version" => format!("用法：{prog} version [--json]\n打印 CLI 版本。\n"),
        _ => help_text(prog),
    }
}

/// 兼容旧导出：默认别名 lmdesk 的总帮助。
pub const HELP: &str = "LmDesk CLI\n用法：\n  lmdesk list              列出连接（ID/名称/类型/主机）\n  lmdesk open <连接名>     在应用中打开连接\n  lmdesk claim <连接名>    认领连接会话（需在设置中允许）\n  lmdesk prefill <连接名> <文本…>  预填文本（只填不回车；send 为别名）\n  lmdesk release <连接名>  释放认领，应用恢复控制\n  lmdesk status            查看应用与 CLI 状态\n  lmdesk doctor            本地离线诊断\n  lmdesk diagnose [连接名]  结构化诊断计划 JSON（只读）\n  lmdesk version           版本\n  lmdesk help              帮助\n退出码：0 成功，2 用法错误，3 连接失败，4 被应用拒绝\n";

