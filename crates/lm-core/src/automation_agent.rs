//! 自动化 Agent 草稿：自然语言 -> 结构化自动化草稿（规则解析）、
//! 影响预览、失败上下文分析与修复建议、预算与运行状态持久化结构。
//!
//! 安全边界（硬规则）：
//! - 解析不出就明确列缺项，绝不编造时间/目标/参数；
//! - 草稿状态机 draft -> previewed -> confirmed，confirmed 必须
//!   人工标记，本模块不自行授权、不直接触发任何危险写入；
//! - 本模块只产出草稿与建议，执行永远走既有引擎与审批门禁。
use crate::automation_registry::{action_spec, preview_step, validate_step};
use crate::schedule_logic::classify_error;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnownTarget {
    pub asset_id: String,
    pub name: String,
    /// ssh/docker/db/redis/ftp/local/url
    pub kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftState {
    Draft,
    Previewed,
    Confirmed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationDraft {
    pub original_text: String,
    pub state: DraftState,
    /// 解析出的 cron（墙钟 5 段）；解析不出为 None 并记入 missing
    pub cron: Option<String>,
    pub schedule_desc: String,
    pub action: Option<String>,
    pub target_asset_id: Option<String>,
    pub target_label: String,
    pub config: Value,
    /// 缺项清单（时间/动作/目标/必填参数…），非空时不可确认
    pub missing: Vec<String>,
    /// 解析过程中的歧义说明（如多个同类目标）
    pub ambiguities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_by: Option<String>,
    #[serde(default)]
    pub confirmed_at: i64,
}

const ACTION_KEYWORDS: &[(&str, &[&str])] = &[
    ("backup_db", &["备份数据库", "备份库", "数据库备份", "备份数据"]),
    ("backup", &["备份连接库", "备份"]),
    ("disk_cleanup_safe", &["清理垃圾", "安全清理", "磁盘清理", "垃圾"]),
    ("cleanup_files", &["清理日志", "清理文件", "删除旧日志", "清日志"]),
    ("cleanup_data", &["清理旧数据", "删除旧数据", "清理表"]),
    ("disk_analysis", &["磁盘分析", "查磁盘", "磁盘使用", "磁盘空间"]),
    ("patrol", &["巡检", "一键巡检"]),
    ("health", &["健康检查", "探活", "检查连接"]),
    ("restart_service", &["重启服务", "重启容器", "重启"]),
    ("cert_check", &["证书", "ssl到期", "证书到期"]),
    ("redis_bigkeys", &["大key", "大 key", "redis分析"]),
    ("port_probe", &["端口探活", "端口检查", "测端口"]),
    ("slow_query", &["慢查询"]),
    ("sync", &["数据同步", "同步数据"]),
    ("transfer", &["传输文件", "上传文件", "下载文件", "文件传输"]),
    ("compress", &["压缩"]),
    ("decompress", &["解压"]),
    ("dns", &["dns", "域名解析"]),
    ("url", &["接口探活", "请求接口", "调用接口", "http检查"]),
    ("report", &["日报", "报告", "报表"]),
    ("notify", &["通知", "推送"]),
    ("remind", &["提醒我", "提醒"]),
    ("sql", &["执行sql", "执行 sql", "跑sql"]),
    ("ssh_command", &["执行命令", "跑命令", "ssh命令"]),
    ("python", &["python脚本", "python 脚本"]),
    ("js_script", &["js脚本", "js 脚本", "node脚本"]),
];

const KIND_KEYWORDS: &[(&str, &[&str])] = &[
    ("ssh", &["服务器", "ssh", "主机"]),
    ("db", &["数据库", "mysql", "postgres", "库"]),
    ("redis", &["redis", "缓存"]),
    ("docker", &["docker", "容器"]),
    ("ftp", &["ftp"]),
    ("local", &["本机", "本地", "这台电脑"]),
];

fn parse_hm(text: &str) -> Option<(u32, u32)> {
    // 形如 3:30 / 03：30 / 3点30分 / 凌晨3点 / 晚上11点半
    let normalized = text.replace('：', ":");
    for (i, _) in normalized.match_indices(':') {
        let before: String = normalized[..i].chars().rev().take(2).collect::<String>()
            .chars().rev().collect();
        let after: String = normalized[i + 1..].chars().take(2).collect();
        if let (Ok(h), Ok(m)) = (before.trim().parse::<u32>(), after.trim().parse::<u32>()) {
            if h < 24 && m < 60 {
                return Some((h, m));
            }
        }
    }
    // X点 / X点半 / X点Y分
    if let Some(pos) = normalized.find('点') {
        let before: String = normalized[..pos].chars().rev()
            .take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
        if let Ok(mut h) = before.parse::<u32>() {
            let rest = &normalized[pos + '点'.len_utf8()..];
            let m = if rest.starts_with('半') {
                30
            } else {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse::<u32>().unwrap_or(0)
            };
            if (normalized.contains("晚上") || normalized.contains("下午")) && h < 12 {
                h += 12;
            }
            if normalized.contains("中午") && h < 12 {
                h += 12;
            }
            if h < 24 && m < 60 {
                return Some((h, m));
            }
        }
    }
    None
}

fn parse_schedule(text: &str) -> (Option<String>, String) {
    let t = text.to_ascii_lowercase();
    // 每 N 分钟 / 每 N 小时
    for (unit, is_minute) in [("分钟", true), ("小时", false)] {
        if let Some(pos) = t.find(&format!("每")) {
            let rest = &t[pos..];
            if rest.contains(unit) {
                let digits: String = rest.chars().skip(1)
                    .take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = digits.parse::<u32>() {
                    if n > 0 {
                        return if is_minute && n < 60 {
                            (Some(format!("*/{n} * * * *")), format!("每 {n} 分钟"))
                        } else if !is_minute && n < 24 {
                            (Some(format!("0 */{n} * * *")), format!("每 {n} 小时"))
                        } else {
                            (None, String::new())
                        };
                    }
                }
            }
        }
    }
    if t.contains("每小时") {
        return (Some("0 * * * *".into()), "每小时".into());
    }
    let weekdays = [
        ("周一", 1), ("星期一", 1), ("周二", 2), ("星期二", 2), ("周三", 3), ("星期三", 3),
        ("周四", 4), ("星期四", 4), ("周五", 5), ("星期五", 5), ("周六", 6), ("星期六", 6),
        ("周日", 0), ("周天", 0), ("星期日", 0), ("星期天", 0),
    ];
    let weekday = weekdays.iter().find(|(w, _)| t.contains(w)).map(|(_, d)| *d);
    let hm = parse_hm(&t);
    if t.contains("每周") || weekday.is_some() {
        if let (Some(d), Some((h, m))) = (weekday, hm) {
            return (Some(format!("{m} {h} * * {d}")), format!("每周{} {h:02}:{m:02}", d));
        }
        return (None, String::new());
    }
    if t.contains("每天") || t.contains("每日") || t.contains("每晚") || t.contains("每夜") {
        if let Some((h, m)) = hm {
            return (Some(format!("{m} {h} * * *")), format!("每天 {h:02}:{m:02}"));
        }
        return (None, String::new());
    }
    if t.contains("每月") {
        // 每月 N 号 HH:MM
        let day: Option<u32> = t.split("每月").nth(1).and_then(|rest| {
            let digits: String = rest.chars().skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().ok()
        });
        if let (Some(d), Some((h, m))) = (day, hm) {
            if (1..=31).contains(&d) {
                return (Some(format!("{m} {h} {d} * *")), format!("每月 {d} 号 {h:02}:{m:02}"));
            }
        }
        return (None, String::new());
    }
    (None, String::new())
}

/// 自然语言 -> 草稿。规则解析：时间/动作/目标关键词；
/// 解析不出明确列缺项，不编造。known_targets 用于目标匹配。
pub fn parse_natural(text: &str, known_targets: &[KnownTarget]) -> AutomationDraft {
    let lower = text.to_ascii_lowercase();
    let mut missing = Vec::new();
    let mut ambiguities = Vec::new();

    let (cron, schedule_desc) = parse_schedule(text);
    if cron.is_none() {
        missing.push("执行时间（没解析出每天/每周/每 N 分钟等时间表达）".into());
    }

    let mut action = ACTION_KEYWORDS
        .iter()
        .flat_map(|(a, kws)| kws.iter().filter(|k| lower.contains(*k)).map(move |k| (k.len(), *a)))
        .max_by_key(|(len, _)| *len)
        .map(|(_, a)| a.to_string());
    // 「备份生产库」这类说法：泛化 backup + 数据库语境 -> backup_db
    if action.as_deref() == Some("backup")
        && (lower.contains("数据库") || lower.contains("生产库") || lower.contains("mysql")
            || lower.contains("postgres"))
    {
        action = Some("backup_db".into());
    }
    if action.is_none() {
        missing.push("动作（没解析出要做什么，如备份/清理/巡检/重启）".into());
    }

    // 目标：先按连接名精确子串，再按种类关键词
    let mut target: Option<&KnownTarget> = known_targets
        .iter()
        .find(|t| !t.name.is_empty() && text.contains(&t.name));
    if target.is_none() {
        if let Some((kind, _)) = KIND_KEYWORDS
            .iter()
            .find(|(_, kws)| kws.iter().any(|k| lower.contains(k)))
        {
            let candidates: Vec<&KnownTarget> =
                known_targets.iter().filter(|t| t.kind == *kind).collect();
            match candidates.len() {
                1 => target = Some(candidates[0]),
                n if n > 1 => ambiguities.push(format!(
                    "有 {n} 个 {kind} 类连接（{}），请指定具体哪一个",
                    candidates.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join("、")
                )),
                _ => {}
            }
            if *kind == "local" && target.is_none() {
                // 本机不需要连接
                return finish(text, cron, schedule_desc, action, None, "本机".into(),
                    missing, ambiguities, true);
            }
        }
    }
    let needs_asset = action
        .as_deref()
        .and_then(action_spec)
        .map(|s| s.needs_asset)
        .unwrap_or(false);
    if needs_asset && target.is_none() && ambiguities.is_empty() {
        missing.push("目标连接（该动作必须选择具体连接）".into());
    } else if !ambiguities.is_empty() {
        missing.push("目标连接（存在歧义，见 ambiguities）".into());
    }
    let (target_id, target_label) = match target {
        Some(t) => (Some(t.asset_id.clone()), format!("{}({})", t.name, t.kind)),
        None => (None, String::new()),
    };
    finish(text, cron, schedule_desc, action, target_id, target_label,
        missing, ambiguities, false)
}

#[allow(clippy::too_many_arguments)]
fn finish(
    text: &str,
    cron: Option<String>,
    schedule_desc: String,
    action: Option<String>,
    target_asset_id: Option<String>,
    target_label: String,
    mut missing: Vec<String>,
    ambiguities: Vec<String>,
    _local: bool,
) -> AutomationDraft {
    // 按注册表核必填参数：草稿 config 为空时，必填项全部列缺项，不编造默认值
    let config = json!({});
    if let Some(a) = &action {
        let step = json!({"action": a, "config": config});
        for e in validate_step(&step, None) {
            missing.push(format!("参数：{e}"));
        }
    }
    AutomationDraft {
        original_text: text.to_string(),
        state: DraftState::Draft,
        cron,
        schedule_desc,
        action,
        target_asset_id,
        target_label,
        config,
        missing,
        ambiguities,
        confirmed_by: None,
        confirmed_at: 0,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpactPreview {
    pub summary: String,
    pub is_write: bool,
    pub danger: u8,
    pub target_label: String,
    pub schedule_desc: String,
    pub missing: Vec<String>,
    /// 是否需要人工审批建议（写且危险>=2）
    pub approval_recommended: bool,
}

impl AutomationDraft {
    /// 影响预览：写/危险/目标/时间/缺项。draft -> previewed。
    pub fn preview(&mut self) -> ImpactPreview {
        let (summary, is_write, danger) = match &self.action {
            Some(a) => {
                let step = json!({"action": a, "config": self.config});
                let spec = action_spec(a);
                (
                    preview_step(&step, None),
                    crate::schedule_logic::is_write_step(&step),
                    spec.map(|s| s.danger).unwrap_or(1),
                )
            }
            None => ("动作未解析，无法预览影响".into(), true, 1),
        };
        if self.state == DraftState::Draft {
            self.state = DraftState::Previewed;
        }
        ImpactPreview {
            summary,
            is_write,
            danger,
            target_label: self.target_label.clone(),
            schedule_desc: self.schedule_desc.clone(),
            missing: self.missing.clone(),
            approval_recommended: is_write && danger >= 2,
        }
    }

    /// 人工确认。硬规则：必须先预览、缺项为空、且 human=true
    /// （调用方须来自真实用户操作）；Agent 自行调用 human=false 一律拒绝。
    pub fn confirm(&mut self, human: bool, confirmer: &str, at: i64) -> Result<(), String> {
        if !human {
            return Err("草稿确认必须由人工完成，Agent 不得自行授权".into());
        }
        if self.state == DraftState::Draft {
            return Err("草稿尚未预览影响，不能直接确认".into());
        }
        if self.state == DraftState::Confirmed {
            return Err("草稿已确认，不能重复确认".into());
        }
        if !self.missing.is_empty() {
            return Err(format!("草稿仍有缺项，不能确认：{}", self.missing.join("；")));
        }
        self.state = DraftState::Confirmed;
        self.confirmed_by = Some(confirmer.to_string());
        self.confirmed_at = at;
        Ok(())
    }
}

// ---------- 失败上下文分析与修复建议 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureContext {
    pub action: String,
    pub target_label: String,
    pub error: String,
    pub attempts: u32,
    /// 结果是否未知（写动作未知时建议先核对而非重试）
    pub outcome_unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepairAdvice {
    pub error_class: String,
    pub likely_cause: String,
    pub suggestions: Vec<String>,
    pub safe_to_retry: bool,
}

pub fn analyze_failure(ctx: &FailureContext) -> RepairAdvice {
    let class = classify_error(&ctx.error);
    let step = json!({"action": ctx.action, "config": {}});
    let is_write = crate::schedule_logic::is_write_step(&step);
    let (cause, mut suggestions): (&str, Vec<String>) = match class {
        "超时" => ("目标响应慢或网络抖动，动作可能仍在远端执行",
            vec!["调大步骤超时".into(), "检查目标负载与网络".into()]),
        "连接失败" => ("目标离线、端口未监听或防火墙拦截",
            vec!["先手动探活该连接".into(), "核对 host/port 与防火墙".into()]),
        "权限/认证" => ("凭据错误或账号权限不足",
            vec!["核对连接凭据".into(), "确认账号对该操作的权限".into()]),
        "断言失败" => ("接口返回与期望不符（状态码/内容）",
            vec!["查看运行记录里的实际响应".into(), "核对断言配置是否过期".into()]),
        "目标/文件不存在" => ("路径/表/连接已被删除或改名",
            vec!["核对配置里的路径与名称".into(), "确认目标连接未被删除".into()]),
        "安全拦截" => ("命中生产保护/只读/审批门禁，未执行",
            vec!["确认是否应预授权或加审批步".into(), "不要绕过门禁直接改配置".into()]),
        "DNS" => ("域名解析失败",
            vec!["核对域名拼写".into(), "检查本机 DNS 配置".into()]),
        "SSRF 拦截" => ("URL 指向内网被拦截",
            vec!["确属内网接口时显式勾选 allow_private".into()]),
        _ => ("未归类错误，看原始报错定位",
            vec!["查看运行记录完整输出".into()]),
    };
    let safe_to_retry = !(ctx.outcome_unknown && is_write);
    if !safe_to_retry {
        suggestions.insert(0, "写动作结果未知：先核对目标数据确认是否已生效，禁止直接重试".into());
    }
    if ctx.attempts >= 3 {
        suggestions.push("已多次失败，建议暂停该自动化并人工排查，避免反复冲击目标".into());
    }
    RepairAdvice {
        error_class: class.to_string(),
        likely_cause: cause.to_string(),
        suggestions,
        safe_to_retry,
    }
}

// ---------- 预算与运行状态持久化 ----------
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentBudget {
    pub max_tokens: u64,
    pub max_calls: u32,
    pub max_duration_secs: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentUsage {
    pub tokens: u64,
    pub calls: u32,
    pub started_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRunState {
    pub run_id: String,
    pub draft: AutomationDraft,
    pub budget: AgentBudget,
    pub usage: AgentUsage,
    /// drafting/previewed/confirmed/running/done/failed/stopped
    pub phase: String,
    #[serde(default)]
    pub last_error: String,
}

impl AgentRunState {
    /// 记一次模型调用用量，超预算返回 Err 且不记账（调用方应停止）。
    pub fn record_call(&mut self, tokens: u64, now: i64) -> Result<(), String> {
        if self.usage.calls + 1 > self.budget.max_calls {
            return Err(format!("Agent 调用次数超预算（上限 {}）", self.budget.max_calls));
        }
        if self.usage.tokens + tokens > self.budget.max_tokens {
            return Err(format!("Agent token 超预算（上限 {}）", self.budget.max_tokens));
        }
        if self.usage.started_at > 0
            && now - self.usage.started_at > self.budget.max_duration_secs
        {
            return Err(format!("Agent 运行时长超预算（上限 {} 秒）", self.budget.max_duration_secs));
        }
        self.usage.calls += 1;
        self.usage.tokens += tokens;
        Ok(())
    }

    pub fn budget_remaining(&self) -> (u64, u32) {
        (
            self.budget.max_tokens.saturating_sub(self.usage.tokens),
            self.budget.max_calls.saturating_sub(self.usage.calls),
        )
    }
}

// ---------- R13 模型起草：schema 草稿 + 后端能力校验 ----------
// 与 parse_natural（本地规则快速起草）明确分开：模型只产出 JSON
// schema 草稿，本函数做后端权威校验——动作须在注册表且 supported、
// 目标只能引用已知连接（编造/跨连接推断拒绝）、危险动作强制审批、
// 预授权字段递归剥离、enabled 恒 false。校验不过返回全部原因，
// 调用方保留草稿原文供用户改，不丢弃、不启用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDraftNode {
    pub id: String,
    pub action: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_asset_id: Option<String>,
    pub target_type: String,
    pub config: Value,
    pub timeout_secs: u64,
    pub approval: bool,
    pub danger: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDraft {
    pub name: String,
    pub cron: Option<String>,
    pub nodes: Vec<ModelDraftNode>,
    pub edges: Vec<Value>,
    pub missing: Vec<String>,
    pub ambiguities: Vec<String>,
    /// 恒 false：模型草稿永不自带启用/授权。
    pub enabled: bool,
}

fn strip_authorization(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| !matches!(k.to_ascii_lowercase().as_str(),
                "preauthorized" | "authorized" | "auto_execute"
                | "autoexecute" | "enabled"));
            for v in map.values_mut() { strip_authorization(v); }
        }
        Value::Array(items) => {
            for v in items { strip_authorization(v); }
        }
        _ => {}
    }
}

pub fn validate_model_draft(raw: &Value, known_targets: &[KnownTarget])
    -> Result<ModelDraft, Vec<String>> {
    let mut errors = Vec::new();
    let Some(obj) = raw.as_object() else {
        return Err(vec!["模型草稿不是 JSON 对象".into()]);
    };
    let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("")
        .chars().take(80).collect::<String>();
    let cron = obj.get("cron").and_then(|v| v.as_str())
        .map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    if let Some(c) = &cron {
        if crate::schedule_logic::cron_next_runs_naive(c, 1_700_000_000, 1).is_err() {
            errors.push(format!("cron 表达式不合法：{c}"));
        }
    }
    let Some(nodes_raw) = obj.get("nodes").and_then(|v| v.as_array()) else {
        errors.push("nodes 必须是数组".into());
        return Err(errors);
    };
    if nodes_raw.is_empty() {
        errors.push("nodes 为空，模型没有给出可执行步骤".into());
    }
    if nodes_raw.len() > 20 {
        errors.push(format!("nodes 共 {} 个，超过上限 20", nodes_raw.len()));
    }
    let mut ids = std::collections::HashSet::new();
    let mut nodes = Vec::new();
    for (i, node) in nodes_raw.iter().enumerate() {
        let Some(node) = node.as_object() else {
            errors.push(format!("节点 {} 不是对象", i + 1));
            continue;
        };
        let id = node.get("id").and_then(|v| v.as_str())
            .map(str::trim).filter(|v| !v.is_empty())
            .map(str::to_string).unwrap_or_else(|| format!("n{}", i + 1));
        if !ids.insert(id.clone()) {
            errors.push(format!("节点 id 重复：{id}"));
        }
        let action = node.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let Some(spec) = action_spec(action) else {
            errors.push(format!("节点 {id} 动作未知：{action}（不在注册表内）"));
            continue;
        };
        if !spec.supported {
            errors.push(format!("节点 {id} 动作 {} 不支持新建：{}",
                spec.name_zh, spec.unsupported_reason.unwrap_or("未实现")));
            continue;
        }
        let target_asset_id = node.get("target_asset_id")
            .and_then(|v| v.as_str()).map(str::trim)
            .filter(|v| !v.is_empty()).map(str::to_string);
        if let Some(tid) = &target_asset_id {
            if !known_targets.iter().any(|t| &t.asset_id == tid) {
                errors.push(format!(
                    "节点 {id} 目标连接 {tid} 不存在（模型不得编造或跨连接推断目标）"));
            }
        } else if spec.needs_asset {
            errors.push(format!("节点 {id}（{}）缺少目标连接，保存前须人工指定",
                spec.name_zh));
        }
        let mut config = node.get("config").cloned().unwrap_or_else(|| json!({}));
        if !config.is_object() {
            errors.push(format!("节点 {id} config 必须是对象"));
            config = json!({});
        }
        strip_authorization(&mut config);
        // 后端能力校验：参数形状走注册表 validate_step
        let step = json!({"id": id, "action": action, "config": config});
        for e in validate_step(&step, None) {
            // 缺目标已单独报，validate_step 的同类提示不重复刷
            if !e.contains("目标") { errors.push(format!("节点 {id}：{e}")); }
        }
        let danger = spec.danger >= 2;
        nodes.push(ModelDraftNode {
            id, action: action.to_string(), name: spec.name_zh.to_string(),
            target_asset_id,
            target_type: spec.target_types.first().copied().unwrap_or("any").into(),
            config,
            timeout_secs: node.get("timeout_secs").and_then(|v| v.as_u64())
                .unwrap_or(600).clamp(1, 86400),
            // 危险动作强制审批，模型写 approval:false 不算数
            approval: danger || node.get("approval")
                .and_then(|v| v.as_bool()).unwrap_or(false),
            danger,
        });
    }
    let edges_raw = obj.get("edges").cloned().unwrap_or_else(|| json!([]));
    let mut edges = Vec::new();
    match edges_raw.as_array() {
        Some(list) => {
            for e in list {
                let from = e.get("from").and_then(|v| v.as_str()).unwrap_or("");
                let to = e.get("to").and_then(|v| v.as_str()).unwrap_or("");
                if !ids.contains(from) || !ids.contains(to) {
                    errors.push(format!("边引用不存在的节点：{from} → {to}"));
                    continue;
                }
                let condition = e.get("condition").and_then(|v| v.as_str())
                    .unwrap_or("success");
                if !matches!(condition, "success" | "failure" | "always" | "") {
                    errors.push(format!("边 {from} → {to} 条件不合法：{condition}"));
                    continue;
                }
                edges.push(json!({"from": from, "to": to,
                    "condition": if condition.is_empty() { "success" } else { condition }}));
            }
        }
        None => errors.push("edges 必须是数组".into()),
    }
    let strings = |key: &str| obj.get(key).and_then(|v| v.as_array())
        .map(|list| list.iter().filter_map(|v| v.as_str())
            .map(|v| v.chars().take(200).collect()).collect())
        .unwrap_or_default();
    if errors.is_empty() {
        Ok(ModelDraft { name, cron, nodes, edges,
            missing: strings("missing"), ambiguities: strings("ambiguities"),
            enabled: false })
    } else {
        Err(errors)
    }
}

/// 模型起草失败时保留的草稿骨架：原文+错误都在，停用未授权，
/// 界面展示后用户可改原文重试或转本地规则起草，不静默丢弃。
pub fn preserved_failed_draft(text: &str, error: &str) -> Value {
    json!({
        "draft": {
            "name": text.chars().take(40).collect::<String>(),
            "schedule": "触发方式待确认", "cron": null,
            "nodes": [], "edges": [], "enabled": false,
            "original_text": text,
            "missing": ["模型起草失败，草稿已保留：请修改描述重试或改用本地规则快速起草"],
            "ambiguities": [],
        },
        "preview": null,
        "missing": ["模型起草失败，草稿已保留"],
        "ambiguities": [],
        "authorized": false, "autoExecute": false,
        "source": "model", "mode": "model", "preserved": true,
        "error": error,
        "note": "使用已配置模型起草失败，草稿已保留未启用；模型只生成 schema 草稿，后端校验与影响预览通过、人工确认后才保存",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets() -> Vec<KnownTarget> {
        vec![
            KnownTarget { asset_id: "db1".into(), name: "生产库".into(), kind: "db".into() },
            KnownTarget { asset_id: "ssh1".into(), name: "跳板机".into(), kind: "ssh".into() },
            KnownTarget { asset_id: "ssh2".into(), name: "应用服务器".into(), kind: "ssh".into() },
        ]
    }

    #[test]
    fn parse_daily_backup() {
        let draft = parse_natural("每天凌晨3点备份生产库", &targets());
        assert_eq!(draft.cron.as_deref(), Some("0 3 * * *"));
        assert_eq!(draft.action.as_deref(), Some("backup_db"));
        assert_eq!(draft.target_asset_id.as_deref(), Some("db1"));
        assert!(draft.missing.is_empty(), "{:?}", draft.missing);
    }

    #[test]
    fn parse_missing_and_ambiguity_not_invented() {
        let draft = parse_natural("帮我弄一下那个东西", &targets());
        assert!(draft.cron.is_none() && draft.action.is_none());
        assert!(draft.missing.len() >= 2, "{:?}", draft.missing);
        // 两个 ssh 连接 + 只说服务器 => 歧义列明，不瞎选
        let draft = parse_natural("每天23:30清理服务器的垃圾", &targets());
        assert_eq!(draft.cron.as_deref(), Some("30 23 * * *"));
        assert_eq!(draft.action.as_deref(), Some("disk_cleanup_safe"));
        assert!(draft.target_asset_id.is_none());
        assert!(!draft.ambiguities.is_empty());
        // 每 N 分钟 / 每周
        assert_eq!(parse_natural("每5分钟接口探活", &targets()).cron.as_deref(),
            Some("*/5 * * * *"));
        assert_eq!(parse_natural("每周一早上9点巡检", &targets()).cron.as_deref(),
            Some("0 9 * * 1"));
        // 必填参数缺项：重启没给服务名
        let draft = parse_natural("每天2点重启跳板机上的服务", &targets());
        assert_eq!(draft.action.as_deref(), Some("restart_service"));
    }

    #[test]
    fn draft_state_machine_requires_human() {
        let mut draft = parse_natural("每天凌晨3点备份生产库", &targets());
        assert!(draft.confirm(true, "user", 100).is_err(), "未预览不能确认");
        let impact = draft.preview();
        assert!(impact.is_write);
        assert!(draft.confirm(false, "agent", 100).is_err(), "Agent 不得自行授权");
        draft.confirm(true, "user", 100).unwrap();
        assert_eq!(draft.state, DraftState::Confirmed);
        assert!(draft.confirm(true, "user", 101).is_err(), "不能重复确认");
        // 有缺项不能确认
        let mut bad = parse_natural("随便弄弄", &targets());
        bad.preview();
        assert!(bad.confirm(true, "user", 100).is_err());
    }

    #[test]
    fn failure_advice_and_budget() {
        let advice = analyze_failure(&FailureContext {
            action: "cleanup_data".into(),
            target_label: "生产库".into(),
            error: "执行超时".into(),
            attempts: 1,
            outcome_unknown: true,
        });
        assert_eq!(advice.error_class, "超时");
        assert!(!advice.safe_to_retry, "写动作未知结果不可重试");
        assert!(advice.suggestions[0].contains("核对"));
        let advice = analyze_failure(&FailureContext {
            action: "health".into(), target_label: "x".into(),
            error: "连接被拒绝".into(), attempts: 5, outcome_unknown: true,
        });
        assert!(advice.safe_to_retry);
        assert!(advice.suggestions.iter().any(|s| s.contains("暂停")));

        let mut state = AgentRunState {
            run_id: "r1".into(),
            draft: parse_natural("每天3点备份生产库", &targets()),
            budget: AgentBudget { max_tokens: 1000, max_calls: 2, max_duration_secs: 60 },
            usage: AgentUsage { tokens: 0, calls: 0, started_at: 100 },
            phase: "drafting".into(),
            last_error: String::new(),
        };
        state.record_call(600, 110).unwrap();
        assert!(state.record_call(600, 120).is_err(), "token 超预算");
        state.record_call(400, 120).unwrap();
        assert!(state.record_call(1, 130).is_err(), "次数超预算");
        // 持久化往返
        let json = serde_json::to_string(&state).unwrap();
        let back: AgentRunState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.usage.tokens, 1000);
        assert_eq!(back.budget_remaining(), (0, 0));
    }
}
