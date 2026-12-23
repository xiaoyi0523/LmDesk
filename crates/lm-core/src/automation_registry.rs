//! 自动化动作注册表：35 个动作逐个登记中文名/分类/参数 schema/
//! 兼容目标/只读与危险等级/真实支持情况，并提供预览与 step 校验。
//!
//! `supported` 对照 src-tauri `commands/schedule_exec.rs` 的 match 分支
//! （含 schedule_url.rs 的 url、schedule.rs 的 disk_cleanup_safe）逐个
//! 核实：35 个动作在执行层都有真实分支，无一是占位/伪成功；但部分
//! 动作有目标种类限制（如 slow_query 仅 MySQL/PostgreSQL），写在
//! `limitations` 里，执行层对不支持的种类如实报错、不假装成功。
use crate::schedule_logic::{danger_of, is_write_action, is_write_step, TARGET_TYPES};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Str,
    Int,
    Num,
    Bool,
    Arr,
    Obj,
    Any,
}
impl ParamType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Str => "字符串",
            Self::Int => "整数",
            Self::Num => "数字",
            Self::Bool => "布尔",
            Self::Arr => "数组",
            Self::Obj => "对象",
            Self::Any => "任意",
        }
    }
    fn matches(self, v: &Value) -> bool {
        match self {
            Self::Str => v.is_string(),
            Self::Int => v.as_i64().is_some() || v.as_u64().is_some(),
            Self::Num => v.is_number(),
            Self::Bool => v.is_boolean(),
            Self::Arr => v.is_array(),
            Self::Obj => v.is_object(),
            Self::Any => !v.is_null(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParamSpec {
    pub name: &'static str,
    pub ty: ParamType,
    pub required: bool,
    pub desc: &'static str,
    /// 执行层等价别名（如 body/script/sql 与 command 同义），任一非空即满足必填。
    pub aliases: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionSpec {
    pub action: &'static str,
    pub name_zh: &'static str,
    pub category: &'static str,
    pub params: Vec<ParamSpec>,
    /// 兼容的 target.type（见 schedule_logic::TARGET_TYPES）。
    pub target_types: &'static [&'static str],
    /// 是否需要选择连接（asset_id）；false 表示本机/无目标也可跑。
    pub needs_asset: bool,
    pub read_only: bool,
    pub danger: u8,
    /// 执行层是否真实实现。false 时 `unsupported_reason` 必填，禁止伪成功。
    pub supported: bool,
    pub unsupported_reason: Option<&'static str>,
    /// 已支持但有边界（如仅某些数据库种类），如实标注。
    pub limitations: &'static str,
}

const fn p(name: &'static str, ty: ParamType, required: bool, desc: &'static str) -> ParamSpec {
    ParamSpec { name, ty, required, desc, aliases: &[] }
}
const fn pa(
    name: &'static str,
    ty: ParamType,
    required: bool,
    desc: &'static str,
    aliases: &'static [&'static str],
) -> ParamSpec {
    ParamSpec { name, ty, required, desc, aliases }
}
use ParamType::*;

const ALL: &[&str] = TARGET_TYPES;
const LOCAL: &[&str] = &["local"];
const LOCAL_SSH: &[&str] = &["local", "ssh"];
const DB: &[&str] = &["db"];
const ASSET_ANY: &[&str] = &["local", "ssh", "docker", "db", "redis", "ftp"];

const BODY: &[ParamSpec] = &[pa("command", Str, true, "命令/脚本正文", &["body", "script", "sql"])];
const EMPTY: &[ParamSpec] = &[];

/// 35 动作注册表，顺序与 schedule_logic::ACTIONS 一致（测试锁定）。
pub fn registry() -> Vec<ActionSpec> {
    let raw: Vec<(&str, &str, &str, Vec<ParamSpec>, &[&str], bool, &str)> = vec![
        ("local_command", "本机命令", "命令", BODY.to_vec(), LOCAL, false, "在本机 shell 执行，与目标连接无关"),
        ("ssh_command", "SSH 命令", "命令", vec![
            pa("command", Str, true, "远端命令", &["body", "script"]),
            p("sudo", Bool, false, "以 sudo -n 执行"),
        ], &["ssh"], true, ""),
        ("docker_command", "Docker 命令", "命令", vec![
            pa("command", Str, true, "容器内命令（sh -c）", &["body", "script"]),
            p("container", Str, false, "容器名/ID（也可填在目标上，二者须居其一）"),
        ], &["docker"], true, "容器名必填：目标 container 与 config.container 至少一个"),
        ("terminal_script", "终端脚本", "命令", vec![
            pa("command", Str, true, "逐行执行的脚本", &["body", "script"]),
            p("stop_on_error", Bool, false, "某行失败即停（默认停）"),
        ], LOCAL_SSH, false, "逐行非交互执行；目标不是 SSH 时落到本机执行"),
        ("sql", "执行 SQL", "数据库", vec![
            pa("sql", Str, true, "SQL 语句", &["command", "body"]),
            p("preauthorized", Bool, false, "生产环境写 SQL 预授权"),
        ], DB, true, "写 SQL 在受保护环境需预授权或审批步"),
        ("backup_db", "备份数据库", "备份", vec![
            p("dir", Str, false, "备份目录（默认 ~/lmdesk-backups）"),
            p("keep", Int, false, "保留份数，超出轮换删除（0=不轮换）"),
            p("tables", Arr, false, "只备份指定表（空=全部）"),
            p("schema", Str, false, "库名（默认连接的 database）"),
            p("include_structure", Bool, false, "含结构（默认 true）"),
            p("include_data", Bool, false, "含数据（默认 true）"),
        ], DB, true, ""),
        ("sync", "数据同步", "数据库", vec![
            p("items", Arr, true, "同步项列表（SyncItem 数组）"),
        ], DB, true, "部分成功时整步报错且标记已生效，禁止整步盲目重试"),
        ("cleanup_data", "清理旧数据", "数据库", vec![
            p("table", Str, true, "表名"),
            p("where", Str, false, "删除条件（空则须 allow_all）"),
            p("allow_all", Bool, false, "允许全表清理"),
            p("max_rows", Int, false, "删除行数硬上限（默认 100000）"),
            p("batch_size", Int, false, "每批行数（默认 1000）"),
        ], DB, true, "仅 MySQL/Doris/StarRocks/PostgreSQL/SQLite 可限行删除，其余种类拒绝执行"),
        ("slow_query", "慢查询采集", "数据库", vec![
            p("limit", Int, false, "采集条数（默认 20，上限 200）"),
        ], DB, true, "仅 MySQL（performance_schema）与 PostgreSQL（pg_stat_statements），其余种类如实报错"),
        ("transfer", "文件传输", "文件", vec![
            p("local_path", Str, true, "本机路径"),
            p("remote_path", Str, true, "远端路径"),
            p("direction", Str, false, "upload/download（默认 upload）"),
        ], &["local", "ssh", "ftp"], false, "SSH 走 SFTP、FTP 走 FTP、无连接为本机复制；其它连接种类不支持"),
        ("compress", "压缩", "文件", vec![
            pa("path", Str, true, "待压缩路径", &["local_path"]),
            p("dest", Str, false, "输出路径"),
            p("format", Str, false, "本机压缩格式"),
            p("level", Int, false, "本机压缩等级"),
        ], LOCAL_SSH, false, "SSH 目标固定 tar.gz；其它连接种类不支持"),
        ("decompress", "解压", "文件", vec![
            pa("path", Str, true, "压缩包路径", &["local_path"]),
            p("dest", Str, false, "解压目录"),
        ], LOCAL_SSH, false, "SSH 目标固定 tar.gz；其它连接种类不支持"),
        ("cleanup_files", "清理文件", "文件", vec![
            pa("path", Str, true, "清理目录", &["dir"]),
            p("keep_days", Int, false, "保留天数（默认 14）"),
            p("max_delete", Int, false, "最多删除个数（默认 500）"),
            p("pattern", Str, false, "文件名包含过滤（仅本机）"),
        ], LOCAL_SSH, false, "本机有禁删清单（/、/etc 等系统目录拒绝批量清理）"),
        ("disk_analysis", "磁盘分析", "巡检", vec![
            p("path", Str, false, "分析路径（默认 ~）"),
            p("threshold_percent", Num, false, "使用率超阈值判失败（0=不判）"),
        ], LOCAL_SSH, false, "SSH 只报 df/du 汇总，本机做完整扫描"),
        ("health", "健康检查", "巡检", vec![
            p("thresholds", Obj, false, "本机 cpu/memory/disk 阈值百分比"),
        ], ASSET_ANY, false, "有连接探活连接，无连接或带 thresholds 查本机指标"),
        ("restart_service", "重启服务", "运维", vec![
            p("service", Str, false, "服务名/容器名（也可填目标 container）"),
            p("sudo", Bool, false, "SSH 下 sudo -n systemctl"),
            p("command", Str, false, "本机自定义重启命令"),
        ], &["local", "ssh", "docker"], false, "Docker 重启容器、SSH systemctl、本机 systemctl 或自定义命令"),
        ("cert_check", "证书检查", "巡检", vec![
            p("host", Str, false, "域名（也可填目标 host）"),
            p("port", Int, false, "端口（默认 443）"),
            p("warn_days", Int, false, "剩余天数预警线（默认 14）"),
        ], &["local", "url"], false, "真 TLS 握手依赖系统 openssl；无 host 时退回连接登记的到期时间"),
        ("patrol", "一键巡检", "巡检", vec![
            p("allow_offline", Bool, false, "有连接离线也不判失败"),
        ], ASSET_ANY, false, "无目标时巡检全部连接；有目标只巡检该连接"),
        ("redis_bigkeys", "Redis 大 key 分析", "巡检", vec![
            p("pattern", Str, false, "key 模式（默认 *）"),
            p("threshold_bytes", Int, false, "大 key 字节阈值（默认 1MiB）"),
            p("max_chunks", Int, false, "SCAN 分片上限（默认 50）"),
            p("fail_if_big", Bool, false, "发现大 key 判失败"),
        ], &["redis"], true, ""),
        ("port_probe", "端口探活", "巡检", vec![
            p("host", Str, false, "主机（也可填目标/连接 host）"),
            p("port", Int, false, "端口（也可填目标/连接 port）"),
            p("protocol", Str, false, "tcp/udp（默认 tcp）"),
            p("timeout_secs", Int, false, "超时秒（默认 5，上限 60）"),
        ], ALL, false, "UDP 超时无回应报状态未知并判失败，不假装在线"),
        ("url", "执行 URL", "网络", vec![
            p("url", Str, false, "请求地址（也可填目标 host）"),
            p("method", Str, false, "HTTP 方法（默认 GET）"),
            p("headers", Obj, false, "请求头"),
            p("query", Obj, false, "查询参数"),
            p("body", Any, false, "请求体（字符串或 JSON）"),
            p("expect_status", Int, false, "期望状态码断言"),
            p("allow_private", Bool, false, "允许内网地址（默认 SSRF 拦截）"),
            p("timeout_secs", Int, false, "超时秒（默认 30）"),
            p("max_redirects", Int, false, "重定向上限（默认 5）"),
        ], &["local", "url"], false, "内网地址默认拦截；跨源重定向剥离认证头"),
        ("dns", "DNS 检查", "网络", vec![
            p("host", Str, false, "域名（也可填目标 host）"),
            p("record_type", Str, false, "记录类型（默认 A）"),
            p("expect_contains", Str, false, "结果须包含"),
            p("fail_on_change", Bool, false, "与上次记录不同判失败"),
        ], &["local", "url"], false, "TXT/MX/CNAME 等走系统 nslookup，缺失如实报错"),
        ("notify", "发送通知", "通知", vec![
            p("title", Str, false, "标题（默认任务名）"),
            pa("text", Str, false, "正文", &["message"]),
            p("level", Str, false, "级别 info/warning/error"),
            p("channels", Arr, false, "渠道列表（默认 feed+toast）"),
        ], ALL, false, "目标无关动作，按目标逐个发送"),
        ("report", "生成报告", "通知", vec![
            p("title", Str, false, "报告标题"),
            p("path", Str, false, "落盘路径（空=只发动态）"),
        ], ALL, false, "汇总本任务历史与连接健康；填 path 才写文件"),
        ("approval", "人工审批", "流程", EMPTY.to_vec(), ALL, false, "审批须单独成组；未获引擎批准直接到达动作层一律拒绝"),
        ("condition", "条件判断", "流程", vec![
            pa("expr", Str, true, "条件表达式", &["expression"]),
        ], ALL, false, "条件不成立判该步失败，后续按 condition 策略决定"),
        ("loop", "循环", "流程", vec![
            p("step", Obj, false, "内层步骤 {action,config}（或 inner）"),
            p("items", Arr, false, "迭代项（或用 count）"),
            p("count", Int, false, "迭代次数（上限 100）"),
        ], ALL, false, "内层步骤必填（step/inner 二选一）；写/只读按内层递归判定"),
        ("subtask", "子任务", "流程", vec![
            pa("schedule_id", Str, true, "子任务 id", &["task_id"]),
            p("variables", Obj, false, "传给子任务的变量"),
        ], ALL, false, "子任务须为流水线且已启用；递归深度上限 5；不能调用自己"),
        ("js_script", "JS 脚本", "脚本", vec![
            pa("command", Str, true, "JS 代码", &["body", "script"]),
            p("node_path", Str, false, "node 路径（默认 node）"),
            p("cwd", Str, false, "工作目录"),
        ], LOCAL, false, "本机 node 真执行，非沙箱；变量经 LM_VARS 传入"),
        ("python", "Python 脚本", "脚本", vec![
            pa("command", Str, true, "Python 代码", &["body", "script"]),
            p("python_path", Str, false, "解释器路径（默认 python3）"),
            p("cwd", Str, false, "工作目录"),
        ], LOCAL, false, "本机 python 真执行，非沙箱；变量经 LM_VARS 传入"),
        ("remind", "提醒", "通知", vec![
            p("title", Str, false, "标题（默认任务名）"),
            pa("text", Str, false, "正文", &["message"]),
            p("level", Str, false, "级别"),
            p("channels", Arr, false, "渠道列表"),
        ], ALL, false, "与 notify 同一执行分支"),
        ("check", "检查", "巡检", vec![
            p("thresholds", Obj, false, "本机 cpu/memory/disk 阈值百分比"),
        ], ASSET_ANY, false, "与 health 同一执行分支"),
        ("backup", "备份", "备份", vec![
            p("dir", Str, false, "备份目录（默认 ~/lmdesk-backups）"),
            p("keep", Int, false, "保留份数（数据库备份时）"),
        ], &["local", "db"], false, "有连接=备份该数据库；无连接=备份连接库本身"),
        ("script", "本机脚本", "命令", BODY.to_vec(), LOCAL, false, "与 local_command 同一执行分支"),
        ("disk_cleanup_safe", "安全磁盘清理", "文件", vec![
            p("paths", Arr, false, "扫描根目录（默认 /var/log、/tmp、/var/cache）"),
            p("path", Str, false, "单个扫描根（paths 为空时）"),
            p("max_bytes", Int, false, "可删总字节上限（默认 5GiB）"),
            p("max_items", Int, false, "可删项数上限（默认 1000）"),
            p("min_age_days", Int, false, "最小文件年龄天数（默认 1）"),
            p("preauthorized", Bool, false, "预授权自动删除（未授权只报告不删）"),
        ], LOCAL_SSH, false, "只删知识库判 safe 的垃圾；超上限整批中止不删；未预授权只报告"),
    ];
    raw.into_iter()
        .map(|(action, name_zh, category, params, target_types, needs_asset, limitations)| {
            ActionSpec {
                action,
                name_zh,
                category,
                params,
                target_types,
                needs_asset,
                read_only: !is_write_action(action),
                danger: danger_of(action),
                supported: true,
                unsupported_reason: None,
                limitations,
            }
        })
        .collect()
}

pub fn action_spec(action: &str) -> Option<ActionSpec> {
    registry().into_iter().find(|s| s.action == action)
}

fn present(cfg: &Value, spec: &ParamSpec) -> Option<Value> {
    for key in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
        if let Some(v) = cfg.get(key) {
            let empty = v.is_null() || v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false);
            if !empty {
                return Some(v.clone());
            }
        }
    }
    None
}

/// 按注册表校验单个 step（可带 target 做兼容校验）。返回错误列表，空=通过。
/// 未知动作、不支持动作、必填缺失、类型错、目标不兼容都报错，绝不放行伪成功。
pub fn validate_step(step: &Value, target: Option<&Value>) -> Vec<String> {
    let mut errs = Vec::new();
    let action = step.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let Some(spec) = action_spec(action) else {
        return vec![format!("未知动作：{action}（不在 35 动作注册表内）")];
    };
    if !spec.supported {
        errs.push(format!(
            "动作「{}」暂不支持：{}",
            spec.name_zh,
            spec.unsupported_reason.unwrap_or("执行层未实现")
        ));
    }
    let cfg = step.get("config").cloned().unwrap_or(Value::Null);
    if !cfg.is_null() && !cfg.is_object() {
        errs.push(format!("步骤「{}」config 须为对象", spec.name_zh));
        return errs;
    }
    for param in &spec.params {
        match present(&cfg, param) {
            None if param.required => errs.push(format!(
                "步骤「{}」缺少必填参数 {}（{}）",
                spec.name_zh, param.name, param.desc
            )),
            Some(v) if !param.ty.matches(&v) => errs.push(format!(
                "步骤「{}」参数 {} 类型应为{}，实际为 {}",
                spec.name_zh,
                param.name,
                param.ty.label(),
                json_type(&v)
            )),
            _ => {}
        }
    }
    // 执行层硬性要求、schema 表达不了的组合约束
    match action {
        "docker_command" => {
            let in_cfg = present(&cfg, &p("container", Str, false, "")).is_some();
            let in_target = target
                .and_then(|t| t.get("container"))
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !in_cfg && !in_target {
                errs.push("Docker 命令须填容器名/ID（目标或 config.container）".into());
            }
        }
        "loop" => {
            let has_inner = ["step", "inner"].iter().any(|k| {
                cfg.get(k).map(|v| v.get("action").is_some()).unwrap_or(false)
            });
            if !has_inner {
                errs.push("循环步须配置内层 step {action,config}".into());
            } else {
                for k in ["step", "inner"] {
                    if let Some(inner) = cfg.get(k).filter(|v| v.get("action").is_some()) {
                        errs.extend(validate_step(inner, target));
                    }
                }
            }
        }
        "cleanup_data" => {
            let where_ok = cfg.get("where").and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty()).unwrap_or(false);
            let allow_all = cfg.get("allow_all").and_then(|v| v.as_bool()).unwrap_or(false);
            if !where_ok && !allow_all {
                errs.push("清理旧数据须填 where 条件（全表清理须显式 allow_all）".into());
            }
        }
        _ => {}
    }
    if let Some(t) = target {
        let ty = t.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if !ty.is_empty() {
            if !TARGET_TYPES.contains(&ty) {
                errs.push(format!("目标类型无效：{ty}"));
            } else if !spec.target_types.contains(&ty) {
                errs.push(format!(
                    "动作「{}」不兼容目标类型 {ty}（支持：{}）",
                    spec.name_zh,
                    spec.target_types.join("/")
                ));
            }
            if spec.needs_asset
                && t.get("asset_id").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty()
                && cfg.get("asset_id").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty()
            {
                errs.push(format!("动作「{}」须选择目标连接", spec.name_zh));
            }
        }
    }
    errs
}

fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "空",
        Value::Bool(_) => "布尔",
        Value::Number(_) => "数字",
        Value::String(_) => "字符串",
        Value::Array(_) => "数组",
        Value::Object(_) => "对象",
    }
}

fn is_secret_param(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["password", "token", "secret", "api_key", "authorization"]
        .iter()
        .any(|k| n.contains(k))
}

/// 人类可读预览：一行说清在哪个目标上做什么、写/只读、危险等级。
/// 敏感参数值掩码，绝不把密钥写进预览/日志。
pub fn preview_step(step: &Value, target: Option<&Value>) -> String {
    let action = step.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let Some(spec) = action_spec(action) else {
        return format!("未知动作 {action}（不可执行）");
    };
    let cfg = step.get("config").cloned().unwrap_or(Value::Null);
    let mut parts: Vec<String> = Vec::new();
    for param in &spec.params {
        if let Some(v) = present(&cfg, param) {
            let shown = if is_secret_param(param.name) {
                "***".to_string()
            } else {
                match &v {
                    Value::String(s) => {
                        let s = s.trim();
                        if s.chars().count() > 60 {
                            format!("{}…", s.chars().take(60).collect::<String>())
                        } else {
                            s.to_string()
                        }
                    }
                    Value::Array(a) => format!("[{} 项]", a.len()),
                    Value::Object(o) => format!("{{{} 个键}}", o.len()),
                    other => other.to_string(),
                }
            };
            parts.push(format!("{}={shown}", param.name));
        }
    }
    let target_label = target
        .map(|t| {
            let label = t.get("label").and_then(|v| v.as_str()).unwrap_or("");
            let ty = t.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if label.is_empty() { ty.to_string() } else { format!("{label}({ty})") }
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "默认目标".into());
    let write = is_write_step(step);
    let kind = if write { "写" } else { "只读" };
    let danger = if spec.danger >= 2 { "，敏感动作" } else { "" };
    let support = if spec.supported { "" } else { "，暂不支持" };
    if parts.is_empty() {
        format!("在{target_label}执行「{}」（{kind}{danger}{support}）", spec.name_zh)
    } else {
        format!(
            "在{target_label}执行「{}」：{}（{kind}{danger}{support}）",
            spec.name_zh,
            parts.join("，")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule_logic::ACTIONS;
    use serde_json::json;

    #[test]
    fn registry_covers_all_35_in_order() {
        let reg = registry();
        assert_eq!(reg.len(), 35);
        assert_eq!(ACTIONS.len(), 35);
        for (spec, action) in reg.iter().zip(ACTIONS.iter()) {
            assert_eq!(spec.action, *action);
            assert!(!spec.name_zh.is_empty());
            assert!(!spec.category.is_empty());
            assert!(!spec.target_types.is_empty());
            for t in spec.target_types {
                assert!(TARGET_TYPES.contains(t), "{} 目标 {t}", spec.action);
            }
            assert_eq!(spec.read_only, !is_write_action(spec.action));
            assert_eq!(spec.danger, danger_of(spec.action));
            if !spec.supported {
                assert!(spec.unsupported_reason.is_some());
            }
        }
    }

    #[test]
    fn validate_missing_type_and_target() {
        // 缺必填
        let errs = validate_step(&json!({"action":"ssh_command","config":{}}),
            Some(&json!({"type":"ssh","asset_id":"a1"})));
        assert!(errs.iter().any(|e| e.contains("command")), "{errs:?}");
        // 别名满足必填
        assert!(validate_step(&json!({"action":"ssh_command","config":{"body":"ls"}}),
            Some(&json!({"type":"ssh","asset_id":"a1"}))).is_empty());
        // 类型错
        let errs = validate_step(&json!({"action":"backup_db","config":{"keep":"七"}}),
            Some(&json!({"type":"db","asset_id":"a1"})));
        assert!(errs.iter().any(|e| e.contains("keep") && e.contains("整数")), "{errs:?}");
        // 目标不兼容
        let errs = validate_step(&json!({"action":"redis_bigkeys","config":{}}),
            Some(&json!({"type":"db","asset_id":"a1"})));
        assert!(errs.iter().any(|e| e.contains("不兼容")), "{errs:?}");
        // 需连接未选
        let errs = validate_step(&json!({"action":"sql","config":{"sql":"select 1"}}),
            Some(&json!({"type":"db"})));
        assert!(errs.iter().any(|e| e.contains("须选择目标连接")), "{errs:?}");
        // 未知动作
        assert_eq!(validate_step(&json!({"action":"nope"}), None).len(), 1);
        // 组合约束
        assert!(!validate_step(&json!({"action":"cleanup_data","config":{"table":"t"}}),
            Some(&json!({"type":"db","asset_id":"a"}))).is_empty());
        assert!(validate_step(&json!({"action":"cleanup_data",
            "config":{"table":"t","where":"id<1"}}),
            Some(&json!({"type":"db","asset_id":"a"}))).is_empty());
        assert!(!validate_step(&json!({"action":"loop","config":{"count":3}}), None).is_empty());
        assert!(validate_step(&json!({"action":"loop","config":{"count":3,
            "step":{"action":"health","config":{}}}}), None).is_empty());
    }

    #[test]
    fn preview_masks_secrets_and_marks_write() {
        let text = preview_step(
            &json!({"action":"url","config":{"url":"https://x.example","method":"POST",
                "bearer_token":"should-not-appear"}}),
            Some(&json!({"type":"url","label":"接口"})),
        );
        assert!(text.contains("执行 URL"), "{text}");
        assert!(text.contains("接口(url)"), "{text}");
        assert!(text.contains("写"), "{text}");
        assert!(!text.contains("should-not-appear"), "{text}");
        let ro = preview_step(&json!({"action":"health","config":{}}), None);
        assert!(ro.contains("只读"), "{ro}");
    }
}
