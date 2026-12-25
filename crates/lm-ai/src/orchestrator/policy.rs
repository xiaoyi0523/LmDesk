//! 策略层：Incident 指纹去重/冷却（5.5）、模型路由与用量预算（5.6）、
//! 出站脱敏预览（5.7）。全部确定性逻辑，不调用模型。

use super::types::{fingerprint_hex, RiskLevel};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- Incident

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Incident {
    pub id: String,
    pub fingerprint: String,
    pub scene: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default)]
    pub severity: RiskLevel,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    /// 来源集合：feed/audit/health/task（去重后合并）。
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub first_seen_ms: i64,
    #[serde(default)]
    pub last_seen_ms: i64,
    #[serde(default)]
    pub count: u64,
    /// open|cooling|resolved
    #[serde(default = "default_incident_status")]
    pub status: String,
    #[serde(default)]
    pub cooldown_until_ms: i64,
}

fn default_incident_status() -> String {
    "open".to_string()
}

/// 标题归一化：去掉数字串与长 id，避免同一事故因计数/时间戳不同而重复。
pub fn normalize_incident_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.peek().is_some_and(|n| n.is_ascii_digit() || *n == '.' || *n == ',') {
                chars.next();
            }
            out.push('#');
        } else if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out.trim().to_string()
}

pub fn incident_fingerprint(scene: &str, asset_id: &str, kind: &str, title: &str) -> String {
    fingerprint_hex(&format!(
        "{}|{}|{}|{}",
        scene,
        asset_id,
        kind,
        normalize_incident_title(title)
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IncidentIngest {
    pub incident: Incident,
    /// true = 新事故或冷却后重开/升级，值得通知；false = 冷却内重复，只计数。
    pub should_notify: bool,
    pub deduplicated: bool,
}

/// 事故注册表：同指纹在冷却期内只计数合并，不重复触发模型/通知。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IncidentRegistry {
    pub incidents: Vec<Incident>,
    #[serde(default = "default_cooldown")]
    pub cooldown_ms: i64,
}

fn default_cooldown() -> i64 {
    6 * 3600 * 1000
}

impl IncidentRegistry {
    pub fn new(cooldown_ms: i64) -> Self {
        Self {
            incidents: Vec::new(),
            cooldown_ms: if cooldown_ms > 0 { cooldown_ms } else { default_cooldown() },
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ingest(
        &mut self,
        scene: &str,
        kind: &str,
        asset_id: &str,
        asset_name: &str,
        severity: RiskLevel,
        title: &str,
        detail: &str,
        source: &str,
        evidence_ref: &str,
        now_ms: i64,
    ) -> IncidentIngest {
        let fp = incident_fingerprint(scene, asset_id, kind, title);
        if let Some(existing) = self.incidents.iter_mut().find(|i| i.fingerprint == fp) {
            let escalated = severity > existing.severity;
            let cooled = now_ms >= existing.cooldown_until_ms;
            let was_resolved = existing.status == "resolved";
            existing.count += 1;
            existing.last_seen_ms = now_ms;
            if severity > existing.severity {
                existing.severity = severity;
            }
            if !source.is_empty() && !existing.sources.iter().any(|s| s == source) {
                existing.sources.push(source.to_string());
            }
            if !evidence_ref.is_empty()
                && !existing.evidence_refs.iter().any(|r| r == evidence_ref)
            {
                existing.evidence_refs.push(evidence_ref.to_string());
            }
            if !detail.is_empty() {
                existing.detail = detail.to_string();
            }
            let should_notify = escalated || cooled || was_resolved;
            if should_notify {
                existing.status = "open".to_string();
                existing.cooldown_until_ms = now_ms + self.cooldown_ms;
            } else {
                existing.status = "cooling".to_string();
            }
            return IncidentIngest {
                incident: existing.clone(),
                should_notify,
                deduplicated: true,
            };
        }
        let incident = Incident {
            id: format!("inc-{}", &fp[fp.len().saturating_sub(12)..]),
            fingerprint: fp,
            scene: scene.to_string(),
            asset_id: asset_id.to_string(),
            asset_name: asset_name.to_string(),
            severity,
            title: title.to_string(),
            detail: detail.to_string(),
            sources: if source.is_empty() {
                Vec::new()
            } else {
                vec![source.to_string()]
            },
            evidence_refs: if evidence_ref.is_empty() {
                Vec::new()
            } else {
                vec![evidence_ref.to_string()]
            },
            first_seen_ms: now_ms,
            last_seen_ms: now_ms,
            count: 1,
            status: "open".to_string(),
            cooldown_until_ms: now_ms + self.cooldown_ms,
        };
        self.incidents.push(incident.clone());
        IncidentIngest {
            incident,
            should_notify: true,
            deduplicated: false,
        }
    }

    pub fn resolve(&mut self, fingerprint: &str) -> bool {
        if let Some(i) = self.incidents.iter_mut().find(|i| i.fingerprint == fingerprint) {
            i.status = "resolved".to_string();
            i.cooldown_until_ms = 0;
            true
        } else {
            false
        }
    }

    /// 按严重度、最近出现排序的开放事故。
    pub fn open_sorted(&self) -> Vec<Incident> {
        let mut list: Vec<Incident> = self
            .incidents
            .iter()
            .filter(|i| i.status != "resolved")
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then(b.last_seen_ms.cmp(&a.last_seen_ms))
        });
        list
    }
}

// ---------------------------------------------------------------- 模型路由

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelTier {
    /// 规则先行，不调模型。
    #[default]
    Rule,
    Light,
    Strong,
}

impl ModelTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Light => "light",
            Self::Strong => "strong",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "rule" => Some(Self::Rule),
            "light" => Some(Self::Light),
            "strong" => Some(Self::Strong),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RoutingDecision {
    pub tier: ModelTier,
    pub reason: String,
    pub max_output_tokens: u32,
    pub timeout_ms: u64,
    /// 选中的模型配置 id（规则层为空）。
    #[serde(default)]
    pub model_id: String,
}

/// 路由：分类/短解释走轻模型，复杂诊断/计划走强模型；无模型或
/// 用户覆盖为 rule 时规则兜底。complexity 0..=100 由调用方按证据量估。
pub fn route_model(
    task_kind: &str,
    complexity: u32,
    evidence_count: usize,
    has_model: bool,
    user_override: Option<ModelTier>,
) -> RoutingDecision {
    if let Some(tier) = user_override {
        return decision(tier, "用户指定模型层级");
    }
    if !has_model {
        return decision(ModelTier::Rule, "未配置可用模型，规则兜底");
    }
    let tier = match task_kind {
        "classify" | "summarize" | "short_explain" | "title" => ModelTier::Light,
        "diagnose" | "plan" | "root_cause" => {
            if complexity >= 60 || evidence_count >= 12 {
                ModelTier::Strong
            } else {
                ModelTier::Light
            }
        }
        _ => {
            if complexity >= 70 {
                ModelTier::Strong
            } else if complexity >= 25 {
                ModelTier::Light
            } else {
                ModelTier::Rule
            }
        }
    };
    let reason = match tier {
        ModelTier::Rule => "任务简单，规则处理不调模型",
        ModelTier::Light => "轻模型分类/短解释",
        ModelTier::Strong => "复杂推理走强模型",
    };
    decision(tier, reason)
}

fn decision(tier: ModelTier, reason: &str) -> RoutingDecision {
    let (max_output_tokens, timeout_ms) = match tier {
        ModelTier::Rule => (0, 0),
        ModelTier::Light => (1024, 30_000),
        ModelTier::Strong => (4096, 120_000),
    };
    RoutingDecision {
        tier,
        reason: reason.to_string(),
        max_output_tokens,
        timeout_ms,
        model_id: String::new(),
    }
}

// ---------------------------------------------------------------- 用量预算

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageBudget {
    #[serde(default = "default_daily_limit")]
    pub daily_token_limit: u64,
    #[serde(default = "default_run_limit")]
    pub per_run_token_limit: u64,
    #[serde(default)]
    pub used_today: u64,
    /// used_today 对应的本地日期（YYYY-MM-DD），跨日自动清零。
    #[serde(default)]
    pub window_day: String,
}

fn default_daily_limit() -> u64 {
    2_000_000
}
fn default_run_limit() -> u64 {
    200_000
}

impl Default for UsageBudget {
    fn default() -> Self {
        Self {
            daily_token_limit: default_daily_limit(),
            per_run_token_limit: default_run_limit(),
            used_today: 0,
            window_day: String::new(),
        }
    }
}

impl UsageBudget {
    pub fn roll_day(&mut self, today: &str) {
        if self.window_day != today {
            self.window_day = today.to_string();
            self.used_today = 0;
        }
    }

    pub fn remaining_today(&self) -> u64 {
        self.daily_token_limit.saturating_sub(self.used_today)
    }

    /// 调用前检查：估算用量超单 run 或当日预算即拒绝（降级规则层）。
    pub fn check(&self, estimated_tokens: u64) -> Result<(), String> {
        if estimated_tokens > self.per_run_token_limit {
            return Err(format!(
                "估算用量 {estimated_tokens} 超单次预算 {}，已降级规则处理",
                self.per_run_token_limit
            ));
        }
        if estimated_tokens > self.remaining_today() {
            return Err(format!(
                "估算用量 {estimated_tokens} 超今日剩余预算 {}，已降级规则处理",
                self.remaining_today()
            ));
        }
        Ok(())
    }

    pub fn record(&mut self, total_tokens: u64) {
        self.used_today = self.used_today.saturating_add(total_tokens);
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageRecord {
    pub ts_ms: i64,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
}

// ---------------------------------------------------------------- 出站脱敏

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RedactionHit {
    pub kind: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OutboundPreview {
    /// 实际将发给模型/外部的脱敏文本（截断后）。
    pub text: String,
    pub original_bytes: usize,
    pub sent_bytes: usize,
    pub truncated: bool,
    pub redactions: Vec<RedactionHit>,
    /// summary|evidence|full
    pub data_scope: String,
    /// 目的地说明（模型 id 或 rule=不外发）。
    pub destination: String,
}

const OUTBOUND_MAX_BYTES: usize = 32 * 1024;

/// 出站脱敏：在 insight::redact_text（密钥键值/IPv4）之上补邮箱、
/// 中国大陆手机号、Bearer/sk- 令牌、URL 内嵌账号密码。
/// 返回 (脱敏文本, 命中统计)。秘密引用本身永不进出站文本由调用方保证。
pub fn redact_outbound(text: &str) -> (String, Vec<RedactionHit>) {
    let mut hits: Vec<RedactionHit> = Vec::new();
    let mut bump = |kind: &str, n: usize, hits: &mut Vec<RedactionHit>| {
        if n > 0 {
            if let Some(h) = hits.iter_mut().find(|h| h.kind == kind) {
                h.count += n;
            } else {
                hits.push(RedactionHit {
                    kind: kind.to_string(),
                    count: n,
                });
            }
        }
    };

    let stage1 = crate::insight::redact_text(text);
    if stage1 != text {
        bump("secret_or_ipv4", 1, &mut hits);
    }

    // 逐 token 处理邮箱/手机号/令牌/URL userinfo
    let mut out = String::with_capacity(stage1.len());
    for token in stage1.split_inclusive(|c: char| c.is_whitespace()) {
        let core = token.trim_end();
        let suffix = &token[core.len()..];
        let lower = core.to_ascii_lowercase();
        let replaced = if lower.starts_with("bearer ") || core.starts_with("sk-") && core.len() > 12 {
            bump("token", 1, &mut hits);
            "***".to_string()
        } else if is_email(core) {
            bump("email", 1, &mut hits);
            "***@***".to_string()
        } else if is_cn_mobile(core) {
            bump("phone", 1, &mut hits);
            "1**********".to_string()
        } else if let Some(masked) = mask_url_userinfo(core) {
            bump("url_userinfo", 1, &mut hits);
            masked
        } else {
            core.to_string()
        };
        out.push_str(&replaced);
        out.push_str(suffix);
    }
    (out, hits)
}

fn is_email(s: &str) -> bool {
    let s = s.trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | ',' | ';'));
    match s.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && domain
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        }
        None => false,
    }
}

fn is_cn_mobile(s: &str) -> bool {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.len() == 11
        && digits.starts_with('1')
        && s.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '+')
        && !s.contains('.')
}

fn mask_url_userinfo(s: &str) -> Option<String> {
    let scheme_end = s.find("://")?;
    let rest = &s[scheme_end + 3..];
    let at = rest.find('@')?;
    let authority_end = rest.find('/').unwrap_or(rest.len());
    if at >= authority_end {
        return None;
    }
    Some(format!(
        "{}://***@{}",
        &s[..scheme_end],
        &rest[at + 1..]
    ))
}

/// 生成出站预览：脱敏 + 字节上限截断（按字符边界），前端发送前展示。
pub fn outbound_preview(text: &str, data_scope: &str, destination: &str) -> OutboundPreview {
    let (redacted, redactions) = redact_outbound(text);
    let mut sent = redacted;
    let mut truncated = false;
    if sent.len() > OUTBOUND_MAX_BYTES {
        let mut cut = OUTBOUND_MAX_BYTES;
        while cut > 0 && !sent.is_char_boundary(cut) {
            cut -= 1;
        }
        sent.truncate(cut);
        sent.push_str("\n…（已截断）");
        truncated = true;
    }
    OutboundPreview {
        sent_bytes: sent.len(),
        text: sent,
        original_bytes: text.len(),
        truncated,
        redactions,
        data_scope: data_scope.to_string(),
        destination: destination.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incident_dedup_cooldown_and_escalation() {
        let mut reg = IncidentRegistry::new(60_000);
        let first = reg.ingest(
            "host", "cpu", "a1", "srv", RiskLevel::Medium,
            "CPU 92% 持续 5 分钟", "", "feed", "e1", 1_000,
        );
        assert!(first.should_notify && !first.deduplicated);
        // 数字变化同指纹，冷却内只计数不通知
        let dup = reg.ingest(
            "host", "cpu", "a1", "srv", RiskLevel::Medium,
            "CPU 97% 持续 9 分钟", "", "audit", "e2", 2_000,
        );
        assert!(dup.deduplicated && !dup.should_notify);
        assert_eq!(dup.incident.count, 2);
        assert_eq!(dup.incident.sources, vec!["feed", "audit"]);
        // 升级立即通知
        let esc = reg.ingest(
            "host", "cpu", "a1", "srv", RiskLevel::Critical,
            "CPU 99% 持续 12 分钟", "", "feed", "e3", 3_000,
        );
        assert!(esc.should_notify);
        // 不同资产不串
        let other = reg.ingest(
            "host", "cpu", "a2", "srv2", RiskLevel::Medium,
            "CPU 92% 持续 5 分钟", "", "feed", "e4", 3_000,
        );
        assert!(!other.deduplicated);
        // 冷却过期后重开通知
        let reopened = reg.ingest(
            "host", "cpu", "a1", "srv", RiskLevel::Critical,
            "CPU 90% 持续 1 分钟", "", "feed", "e5", 3_000 + 60_001,
        );
        assert!(reopened.should_notify);
        assert_eq!(reg.open_sorted().len(), 2);
    }

    #[test]
    fn routing_rules() {
        assert_eq!(route_model("diagnose", 80, 20, true, None).tier, ModelTier::Strong);
        assert_eq!(route_model("diagnose", 10, 2, true, None).tier, ModelTier::Light);
        assert_eq!(route_model("classify", 90, 0, true, None).tier, ModelTier::Light);
        assert_eq!(route_model("diagnose", 80, 20, false, None).tier, ModelTier::Rule);
        assert_eq!(
            route_model("diagnose", 80, 20, true, Some(ModelTier::Rule)).tier,
            ModelTier::Rule
        );
    }

    #[test]
    fn budget_check_and_roll_day() {
        let mut budget = UsageBudget {
            daily_token_limit: 1_000,
            per_run_token_limit: 400,
            used_today: 0,
            window_day: "2026-12-25".into(),
        };
        assert!(budget.check(401).is_err());
        assert!(budget.check(400).is_ok());
        budget.record(800);
        assert_eq!(budget.remaining_today(), 200);
        assert!(budget.check(300).is_err());
        budget.roll_day("2026-12-26");
        assert_eq!(budget.used_today, 0);
        assert!(budget.check(400).is_ok());
    }

    #[test]
    fn outbound_redaction_covers_secrets() {
        let text = "password=hunter2 host 192.168.1.10 mail a@b.com phone 13800138000 \
                    url mysql://root:s3cret@db.internal:3306/app key sk-1234567890abcdef";
        let (redacted, hits) = redact_outbound(text);
        assert!(!redacted.contains("hunter2"), "{redacted}");
        assert!(!redacted.contains("192.168.1.10"), "{redacted}");
        assert!(!redacted.contains("a@b.com"), "{redacted}");
        assert!(!redacted.contains("13800138000"), "{redacted}");
        assert!(!redacted.contains("s3cret"), "{redacted}");
        assert!(!redacted.contains("sk-1234567890abcdef"), "{redacted}");
        assert!(!hits.is_empty());
        let preview = outbound_preview(&"x".repeat(40_000), "evidence", "m1");
        assert!(preview.truncated);
        assert!(preview.sent_bytes <= 32 * 1024 + 32);
    }
}
