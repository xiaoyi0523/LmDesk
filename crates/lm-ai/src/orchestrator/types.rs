//! AI 全域融合核心 DTO（路线第 5.1/5.3/5.4 节）。
//!
//! 约束写进类型方法而不是靠提示词：事实必须关联 evidence_id；计划步骤
//! 绑定 asset_id/resource_id 与参数哈希，改目标/参数即失效；Run 状态机
//! 只允许合法迁移，事件 seq 单调递增支持断线恢复。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 确定性哈希（FNV-1a 64）：证据/参数指纹用，不做安全用途，
/// 前缀标明算法避免被误当 SHA。同一输入跨进程结果一致。
pub fn fingerprint_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

/// JSON 规范化：对象键递归排序，保证参数哈希与键序无关。
pub fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            let parts: Vec<String> = sorted
                .iter()
                .map(|(k, v)| format!("{}:{}", Value::String((*k).clone()), canonical_json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------- 上下文

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Selection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// 原位选区摘录（A03）：只放经同意范围裁剪后的短摘录，
    /// 默认不发送整段 SQL/终端历史/文件内容；落盘前由 journal 清除。
    #[serde(default, skip_serializing_if = "Option::is_none")] pub excerpt: Option<String>,
    /// sql|terminal|file|error|text：摘录来源类型。
    #[serde(default, skip_serializing_if = "Option::is_none")] pub excerpt_kind: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimeRange {
    #[serde(default)] pub from_ms: i64,
    #[serde(default)] pub to_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Consent {
    /// read_only | propose | execute_approved
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)] pub allow_write: bool,
    /// 是否允许把（脱敏后）证据发给外部模型；false 时只走规则兜底。
    #[serde(default = "default_true")]
    pub allow_model: bool,
    /// summary | evidence | full：出站数据范围，默认只发证据摘要。
    #[serde(default = "default_data_scope")]
    pub data_scope: String,
}

fn default_scope() -> String {
    "propose".to_string()
}
fn default_true() -> bool {
    true
}
fn default_data_scope() -> String {
    "evidence".to_string()
}

impl Default for Consent {
    fn default() -> Self {
        Self {
            scope: default_scope(),
            allow_write: false,
            allow_model: true,
            data_scope: default_data_scope(),
        }
    }
}

/// 统一上下文信封：后端解析实际 ID，模型不能改授权（路线 5.1）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextEnvelope {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)] pub context_id: String,
    /// home|incident|database|sql|host|docker|disk|file|transfer|automation|terminal
    pub scene: String,
    #[serde(default)] pub project_id: String,
    #[serde(default)] pub asset_ids: Vec<String>,
    #[serde(default)] pub environment: String,
    #[serde(default)] pub selection: Selection,
    #[serde(default)] pub time_range: TimeRange,
    #[serde(default)] pub evidence_refs: Vec<String>,
    #[serde(default)] pub consent: Consent,
    /// 资源快照版本；计划绑定它，版本变化计划失效。
    #[serde(default)] pub snapshot_revision: String,
    #[serde(default)] pub created_at_ms: i64,
}

fn default_version() -> u32 {
    1
}

impl Default for ContextEnvelope {
    fn default() -> Self {
        Self {
            version: 1,
            context_id: String::new(),
            scene: "incident".to_string(),
            project_id: String::new(),
            asset_ids: Vec::new(),
            environment: String::new(),
            selection: Selection::default(),
            time_range: TimeRange::default(),
            evidence_refs: Vec::new(),
            consent: Consent::default(),
            snapshot_revision: String::new(),
            created_at_ms: 0,
        }
    }
}

impl ContextEnvelope {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("不支持的 ContextEnvelope 版本：{}", self.version));
        }
        if self.scene.trim().is_empty() {
            return Err("scene 不能为空".to_string());
        }
        if self.time_range.from_ms > 0
            && self.time_range.to_ms > 0
            && self.time_range.from_ms > self.time_range.to_ms
        {
            return Err("time_range 起止颠倒".to_string());
        }
        if self.consent.allow_write && self.consent.scope == "read_only" {
            return Err("read_only 范围不允许 allow_write".to_string());
        }
        if !matches!(
            self.consent.scope.as_str(),
            "read_only" | "propose" | "execute_approved"
        ) {
            return Err(format!("未知 consent.scope：{}", self.consent.scope));
        }
        if !matches!(self.consent.data_scope.as_str(), "summary" | "evidence" | "full") {
            return Err(format!("未知 consent.data_scope：{}", self.consent.data_scope));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- 证据

/// 类型化源引用（A04）：证据跳转按 {source,id,asset_id,at_ms}
/// 精确定位原行，不再只跳到枢纽页签丢行 ID。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SourceRef {
    /// audit|task|health|feed|asset
    #[serde(default)] pub source: String,
    /// 原始记录 id（审计 id/任务 id/资产 id/feed 条目 id）。
    #[serde(default)] pub id: String,
    #[serde(default)] pub asset_id: String,
    /// 原始事件时间（毫秒），0=未知。
    #[serde(default)] pub at_ms: i64,
}

/// 每来源采集覆盖（A02）：total/returned/truncated/error 如实传递，
/// 截断或出错时禁止得出「无失败」结论。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SourceCoverage {
    pub source: String,
    #[serde(default)] pub total: usize,
    #[serde(default)] pub returned: usize,
    #[serde(default)] pub truncated: bool,
    #[serde(default)] pub error: String,
}

/// 一条证据：含来源、采集状态、哈希、脱敏级别、TTL，可跳转原页面。
/// status=empty/unavailable 表示如实标注无数据，禁止据此编造结论。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Evidence {
    pub id: String,
    /// feed|audit|health|task|asset|monitor|docker|disk|knowledge|manual
    pub source: String,
    pub kind: String,
    #[serde(default)] pub asset_id: String,
    pub title: String,
    #[serde(default)] pub detail: String,
    /// 事件时间（事发时刻，毫秒）；0=未知，禁止用采集/刷新时刻冒充。
    #[serde(default)] pub event_at_ms: i64,
    /// 采样时间（健康检查等样本时刻，毫秒）；0=无采样概念/未知。
    #[serde(default)] pub sampled_at_ms: i64,
    /// 采集时间（本次诊断取到证据的时刻，毫秒）。
    #[serde(default)] pub collected_at_ms: i64,
    /// historical|current_snapshot|unknown（A01）：历史分值只由
    /// historical 且事件时间落在窗口内的证据贡献；当前快照只作
    /// 辅助上下文单独分区展示，不混算进历史窗。
    #[serde(default = "default_time_kind")] pub time_kind: String,
    /// ok|empty|unavailable|stale
    #[serde(default = "default_evidence_status")]
    pub status: String,
    #[serde(default)] pub hash: String,
    /// none|redacted|summary_only
    #[serde(default = "default_redaction")]
    pub redaction_level: String,
    #[serde(default)] pub ttl_ms: i64,
    /// 跳转引用：asset_id/审计 id/任务 id 等原样透传（兼容旧前端）。
    #[serde(default)] pub jump_ref: String,
    /// 类型化源引用（A04），跳转定位以它为准。
    #[serde(default)] pub source_ref: SourceRef,
}

fn default_time_kind() -> String {
    "unknown".to_string()
}

fn default_evidence_status() -> String {
    "ok".to_string()
}
fn default_redaction() -> String {
    "redacted".to_string()
}

impl Evidence {
    pub fn new(
        id: impl Into<String>,
        source: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        detail: impl Into<String>,
        collected_at_ms: i64,
    ) -> Self {
        let mut ev = Self {
            id: id.into(),
            source: source.into(),
            kind: kind.into(),
            title: title.into(),
            detail: detail.into(),
            collected_at_ms,
            // derive(Default) 不走 serde 默认值，必须显式给状态；
            // 此前 status 为空串导致 is_usable 恒假、证据全不可用。
            status: "ok".to_string(),
            time_kind: "unknown".to_string(),
            // 尚未过脱敏器，如实标 none；采集层脱敏后改 redacted。
            redaction_level: "none".to_string(),
            ..Default::default()
        };
        ev.refresh_hash();
        ev
    }

    pub fn refresh_hash(&mut self) {
        self.hash = fingerprint_hex(&format!(
            "{}|{}|{}|{}|{}",
            self.source, self.kind, self.asset_id, self.title, self.detail
        ));
    }

    pub fn is_usable(&self) -> bool {
        self.status == "ok"
    }

    /// 设置三时间与时间类别（A01）。kind 取
    /// historical|current_snapshot|unknown，非法值按 unknown。
    pub fn with_times(
        mut self,
        event_at_ms: i64,
        sampled_at_ms: i64,
        collected_at_ms: i64,
        kind: &str,
    ) -> Self {
        self.event_at_ms = event_at_ms;
        self.sampled_at_ms = sampled_at_ms;
        self.collected_at_ms = collected_at_ms;
        self.time_kind = match kind {
            "historical" | "current_snapshot" => kind.to_string(),
            _ => "unknown".to_string(),
        };
        self
    }

    pub fn with_source_ref(mut self, source: &str, id: &str, asset_id: &str, at_ms: i64) -> Self {
        self.source_ref = SourceRef {
            source: source.to_string(),
            id: id.to_string(),
            asset_id: asset_id.to_string(),
            at_ms,
        };
        if self.jump_ref.is_empty() {
            self.jump_ref = id.to_string();
        }
        self
    }

    /// 是否计入历史窗分值：仅历史事件且事件时间在窗内（to=0 无上限）。
    pub fn counts_in_history(&self, from_ms: i64, to_ms: i64) -> bool {
        self.is_usable()
            && self.time_kind == "historical"
            && self.event_at_ms > 0
            && self.event_at_ms >= from_ms
            && (to_ms <= 0 || self.event_at_ms <= to_ms)
    }
}

// ---------------------------------------------------------------- 诊断 DTO

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Fact {
    pub text: String,
    /// 每条事实必须关联至少一条证据（validate 强制）。
    #[serde(default)] pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Hypothesis {
    pub text: String,
    #[serde(default)] pub evidence_ids: Vec<String>,
    /// 假设的验证方式（路线 5.3：假设有验证方式）。
    #[serde(default)] pub verification: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Recommendation {
    #[serde(default)] pub id: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub rationale: String,
    #[serde(default)] pub evidence_ids: Vec<String>,
    #[serde(default)] pub risk: RiskLevel,
    /// inspect|draft|execute_approved|manual
    #[serde(default = "default_action_kind")]
    pub action_kind: String,
}

fn default_action_kind() -> String {
    "inspect".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Diagnosis {
    #[serde(default)] pub id: String,
    #[serde(default)] pub context_id: String,
    #[serde(default)] pub summary: String,
    #[serde(default)] pub facts: Vec<Fact>,
    #[serde(default)] pub hypotheses: Vec<Hypothesis>,
    #[serde(default)] pub recommendations: Vec<Recommendation>,
    /// 缺失/不可采集的证据，如实列出，不当作正常。
    #[serde(default)] pub missing_evidence: Vec<String>,
    #[serde(default)] pub severity: RiskLevel,
    /// model|rule
    #[serde(default = "default_generated_by")]
    pub generated_by: String,
    #[serde(default)] pub model_id: String,
    #[serde(default)] pub created_at_ms: i64,
}

fn default_generated_by() -> String {
    "rule".to_string()
}

impl Diagnosis {
    /// 事实引用率校验：事实只能引用 usable（status=ok）证据，
    /// 引用 empty/unavailable 或不存在证据直接判不合格；
    /// 假设/建议的引用也必须真实存在。
    pub fn validate_against(&self, evidence: &[Evidence]) -> Result<(), String> {
        let usable: std::collections::HashSet<&str> = evidence
            .iter()
            .filter(|e| e.is_usable())
            .map(|e| e.id.as_str())
            .collect();
        for fact in &self.facts {
            if fact.evidence_ids.is_empty() {
                return Err(format!("事实缺少 evidence_id：{}", fact.text));
            }
            for id in &fact.evidence_ids {
                if !usable.contains(id.as_str()) {
                    return Err(format!(
                        "事实引用不可用或不存在的证据 {id}：{}",
                        fact.text
                    ));
                }
            }
        }
        for hyp in &self.hypotheses {
            if hyp.verification.trim().is_empty() {
                return Err(format!("假设缺少验证方式：{}", hyp.text));
            }
            for id in &hyp.evidence_ids {
                if !usable.contains(id.as_str()) {
                    return Err(format!("假设引用不可用或不存在的证据 {id}：{}", hyp.text));
                }
            }
        }
        for rec in &self.recommendations {
            for id in &rec.evidence_ids {
                if !usable.contains(id.as_str()) {
                    return Err(format!("建议引用不可用或不存在的证据 {id}：{}", rec.title));
                }
            }
        }
        Ok(())
    }

    /// 模型输出清洗（简版，完整清洗见 diagnosis::clean_model_diagnosis）：
    /// 事实只许引用 usable 证据；假设编造的 evidence_id 剥离；
    /// 建议无有效引用直接丢弃。返回丢弃的事实+建议条数。
    pub fn retain_valid_facts(&mut self, evidence: &[Evidence]) -> usize {
        let usable: std::collections::HashSet<&str> = evidence
            .iter()
            .filter(|e| e.is_usable())
            .map(|e| e.id.as_str())
            .collect();
        let before = self.facts.len() + self.recommendations.len();
        self.facts.retain(|f| {
            !f.text.trim().is_empty()
                && !f.evidence_ids.is_empty()
                && f.evidence_ids.iter().all(|id| usable.contains(id.as_str()))
        });
        for hyp in &mut self.hypotheses {
            hyp.evidence_ids.retain(|id| usable.contains(id.as_str()));
        }
        for rec in &mut self.recommendations {
            rec.evidence_ids.retain(|id| usable.contains(id.as_str()));
        }
        self.recommendations
            .retain(|r| !r.title.trim().is_empty() && !r.evidence_ids.is_empty());
        before - (self.facts.len() + self.recommendations.len())
    }
}

// ---------------------------------------------------------------- 计划 DTO

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "medium" | "warning" => Self::Medium,
            "high" => Self::High,
            "critical" => Self::Critical,
            _ => Self::Low,
        }
    }
    pub fn requires_approval(&self) -> bool {
        matches!(self, Self::High | Self::Critical)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Verification {
    /// check_tool|metric_compare|manual|none
    #[serde(default = "default_verification_kind")]
    pub kind: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub tool: String,
    #[serde(default)] pub params: Value,
    #[serde(default)] pub expected: String,
    #[serde(default)] pub timeout_ms: u64,
}

fn default_verification_kind() -> String {
    "manual".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VerificationResult {
    pub step_id: String,
    /// passed|failed|unknown|skipped
    pub status: String,
    #[serde(default)] pub detail: String,
    #[serde(default)] pub evidence_ids: Vec<String>,
    #[serde(default)] pub checked_at_ms: i64,
}

/// 计划步骤：绑定 asset_id/resource_id/params 哈希/风险/前置/验证/回滚。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PlanStep {
    #[serde(default)] pub id: String,
    #[serde(default)] pub order: u32,
    #[serde(default)] pub title: String,
    #[serde(default)] pub tool: String,
    #[serde(default)] pub asset_id: String,
    #[serde(default)] pub resource_id: String,
    #[serde(default)] pub params: Value,
    /// bind() 计算；改目标/参数后与重算值不一致即失效。
    #[serde(default)] pub params_hash: String,
    #[serde(default)] pub expected_effect: String,
    #[serde(default)] pub risk: RiskLevel,
    /// none|read|write|destructive
    #[serde(default = "default_side_effect")]
    pub side_effect: String,
    #[serde(default)] pub preconditions: Vec<String>,
    #[serde(default)] pub verification: Verification,
    #[serde(default)] pub rollback: String,
    /// 真实批准 id；AI 输出里自带的 approval 不算批准（路线 5.3）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
}

fn default_side_effect() -> String {
    "read".to_string()
}

impl PlanStep {
    pub fn compute_hash(&self) -> String {
        fingerprint_hex(&format!(
            "{}|{}|{}|{}",
            self.tool,
            self.asset_id,
            self.resource_id,
            canonical_json(&self.params)
        ))
    }

    /// 冻结绑定：写入参数哈希。之后任何改动都会让 is_binding_valid 变假。
    pub fn bind(&mut self) {
        self.params_hash = self.compute_hash();
    }

    pub fn is_binding_valid(&self) -> bool {
        !self.params_hash.is_empty() && self.params_hash == self.compute_hash()
    }

    pub fn is_write(&self) -> bool {
        matches!(self.side_effect.as_str(), "write" | "destructive")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Proposal {
    #[serde(default)] pub id: String,
    #[serde(default)] pub diagnosis_id: String,
    #[serde(default)] pub context_id: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub steps: Vec<PlanStep>,
    /// draft|validated|invalidated|approved|rejected|expired|
    /// waiting_approval|executed|partial|failed（执行闭环回写）
    #[serde(default = "default_proposal_status")]
    pub status: String,
    /// 绑定的资源快照版本，与 ContextEnvelope 不一致即失效。
    #[serde(default)] pub snapshot_revision: String,
    #[serde(default)] pub created_at_ms: i64,
    #[serde(default)] pub expires_at_ms: i64,
}

fn default_proposal_status() -> String {
    "draft".to_string()
}

impl Proposal {
    pub fn bind_all(&mut self) {
        for step in &mut self.steps {
            step.bind();
        }
    }

    /// 改参数/目标/版本后调用：任一步绑定失效或快照变化 -> invalidated。
    pub fn invalidate_if_changed(&mut self, current_snapshot_revision: &str) -> bool {
        let snapshot_changed = !self.snapshot_revision.is_empty()
            && !current_snapshot_revision.is_empty()
            && self.snapshot_revision != current_snapshot_revision;
        let step_changed = self
            .steps
            .iter()
            .any(|s| !s.params_hash.is_empty() && !s.is_binding_valid());
        if snapshot_changed || step_changed {
            self.status = "invalidated".to_string();
            true
        } else {
            false
        }
    }

    pub fn max_risk(&self) -> RiskLevel {
        self.steps.iter().map(|s| s.risk).max().unwrap_or_default()
    }
}

// ---------------------------------------------------------------- Run 状态机

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
    Queued,
    Collecting,
    Analyzing,
    WaitingApproval,
    Executing,
    Verifying,
    Completed,
    Partial,
    Failed,
    Cancelled,
    /// 外部执行结果未知：先核查，禁止当失败直接重试写操作。
    Unknown,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Collecting => "collecting",
            Self::Analyzing => "analyzing",
            Self::WaitingApproval => "waiting_approval",
            Self::Executing => "executing",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => Self::Queued,
            "collecting" => Self::Collecting,
            "analyzing" => Self::Analyzing,
            "waiting_approval" => Self::WaitingApproval,
            "executing" => Self::Executing,
            "verifying" => Self::Verifying,
            "completed" => Self::Completed,
            "partial" => Self::Partial,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Partial | Self::Failed | Self::Cancelled
        )
    }

    /// 合法迁移表（路线 5.4 全套状态）。终态不可再迁移；
    /// unknown 只能核查后落到 verifying/completed/partial/failed；
    /// executing/verifying 可回到 waiting_approval（只读步骤已跑、
    /// 写步骤未确认时等用户确认后再执行，不假装完成）。
    pub fn can_transition_to(&self, next: RunStatus) -> bool {
        use RunStatus::*;
        if *self == next {
            return true;
        }
        matches!(
            (self, next),
            (Queued, Collecting)
                | (Queued, Cancelled)
                | (Queued, Failed)
                | (Collecting, Analyzing)
                | (Collecting, Failed)
                | (Collecting, Cancelled)
                | (Analyzing, WaitingApproval)
                | (Analyzing, Executing)
                | (Analyzing, Completed)
                | (Analyzing, Partial)
                | (Analyzing, Failed)
                | (Analyzing, Cancelled)
                | (WaitingApproval, Executing)
                | (WaitingApproval, Cancelled)
                | (WaitingApproval, Failed)
                | (Executing, Verifying)
                | (Executing, WaitingApproval)
                | (Executing, Completed)
                | (Executing, Partial)
                | (Executing, Failed)
                | (Executing, Cancelled)
                | (Executing, Unknown)
                | (Verifying, WaitingApproval)
                | (Verifying, Completed)
                | (Verifying, Partial)
                | (Verifying, Failed)
                | (Verifying, Unknown)
                | (Unknown, Verifying)
                | (Unknown, Completed)
                | (Unknown, Partial)
                | (Unknown, Failed)
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunEvent {
    /// 单调递增序号，断线恢复按 seq 增量拉取。
    pub seq: u64,
    pub run_id: String,
    pub ts_ms: i64,
    /// created|status|evidence|diagnosis|proposal|approval|execution|verification|note|error
    pub kind: String,
    #[serde(default)] pub status: String,
    #[serde(default)] pub message: String,
    #[serde(default)] pub payload: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunSummary {
    pub run_id: String,
    pub status: RunStatus,
    #[serde(default)] pub started_at_ms: i64,
    #[serde(default)] pub finished_at_ms: i64,
    #[serde(default)] pub diagnosis_id: String,
    #[serde(default)] pub proposal_id: String,
    #[serde(default)] pub evidence_count: usize,
    #[serde(default)] pub verifications: Vec<VerificationResult>,
    #[serde(default)] pub summary: String,
    #[serde(default)] pub remaining_risks: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunRecord {
    pub id: String,
    #[serde(default)] pub title: String,
    pub context: ContextEnvelope,
    #[serde(default)] pub status: RunStatus,
    #[serde(default)] pub created_at_ms: i64,
    #[serde(default)] pub updated_at_ms: i64,
    #[serde(default)] pub events: Vec<RunEvent>,
    #[serde(default)] pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<Diagnosis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<RunSummary>,
    #[serde(default)] pub next_seq: u64,
    /// 乐观并发版本（A06）：保存须带读到的 expected_revision，
    /// journal 条件更新成功后 +1，过期写者被拒绝不覆盖。
    #[serde(default)] pub revision: u64,
    /// 幂等执行 ID（A06）：同一执行请求重复提交只认领一次。
    #[serde(default)] pub execution_id: String,
}

impl RunRecord {
    pub fn new(id: impl Into<String>, title: impl Into<String>, context: ContextEnvelope, now_ms: i64) -> Self {
        let mut run = Self {
            id: id.into(),
            title: title.into(),
            context,
            status: RunStatus::Queued,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            events: Vec::new(),
            evidence: Vec::new(),
            diagnosis: None,
            proposal: None,
            summary: None,
            next_seq: 1,
            revision: 0,
            execution_id: String::new(),
        };
        run.append_event(now_ms, "created", "run 已创建", Value::Null);
        run
    }

    pub fn append_event(
        &mut self,
        ts_ms: i64,
        kind: impl Into<String>,
        message: impl Into<String>,
        payload: Value,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.updated_at_ms = ts_ms;
        self.events.push(RunEvent {
            seq,
            run_id: self.id.clone(),
            ts_ms,
            kind: kind.into(),
            status: self.status.as_str().to_string(),
            message: message.into(),
            payload,
        });
        seq
    }

    pub fn transition(
        &mut self,
        next: RunStatus,
        ts_ms: i64,
        message: impl Into<String>,
    ) -> Result<(), String> {
        if !self.status.can_transition_to(next) {
            return Err(format!(
                "run 状态不允许 {} -> {}",
                self.status.as_str(),
                next.as_str()
            ));
        }
        self.status = next;
        self.append_event(ts_ms, "status", message, Value::Null);
        Ok(())
    }

    /// seq 之后的增量事件（断线恢复）。
    pub fn events_after(&self, seq: u64) -> Vec<RunEvent> {
        self.events.iter().filter(|e| e.seq > seq).cloned().collect()
    }

    pub fn build_summary(&self, finished_at_ms: i64, summary: impl Into<String>) -> RunSummary {
        RunSummary {
            run_id: self.id.clone(),
            status: self.status,
            started_at_ms: self.created_at_ms,
            finished_at_ms,
            diagnosis_id: self
                .diagnosis
                .as_ref()
                .map(|d| d.id.clone())
                .unwrap_or_default(),
            proposal_id: self
                .proposal
                .as_ref()
                .map(|p| p.id.clone())
                .unwrap_or_default(),
            evidence_count: self.evidence.len(),
            verifications: Vec::new(),
            summary: summary.into(),
            remaining_risks: self
                .diagnosis
                .as_ref()
                .map(|d| d.missing_evidence.clone())
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn context_validation() {
        let mut ctx = ContextEnvelope::default();
        assert!(ctx.validate().is_ok());
        ctx.consent.scope = "read_only".into();
        ctx.consent.allow_write = true;
        assert!(ctx.validate().is_err());
        ctx.consent.allow_write = false;
        ctx.time_range = TimeRange { from_ms: 10, to_ms: 5 };
        assert!(ctx.validate().is_err());
    }

    #[test]
    fn fact_must_reference_evidence() {
        let ev = vec![Evidence::new("e1", "audit", "failure", "失败", "detail", 1)];
        let mut diag = Diagnosis {
            summary: "s".into(),
            facts: vec![
                Fact { text: "有证据".into(), evidence_ids: vec!["e1".into()] },
                Fact { text: "编造".into(), evidence_ids: vec!["nope".into()] },
                Fact { text: "无证据".into(), evidence_ids: vec![] },
            ],
            ..Default::default()
        };
        assert!(diag.validate_against(&ev).is_err());
        assert_eq!(diag.retain_valid_facts(&ev), 2);
        assert_eq!(diag.facts.len(), 1);
        assert!(diag.validate_against(&ev).is_ok());
    }

    #[test]
    fn plan_binding_invalidates_on_param_change() {
        let mut step = PlanStep {
            id: "s1".into(),
            title: "重启".into(),
            tool: "docker_health_snapshot".into(),
            asset_id: "a1".into(),
            params: json!({"b": 2, "a": 1}),
            ..Default::default()
        };
        step.bind();
        assert!(step.is_binding_valid());
        // 键序变化不失效（规范化哈希）
        step.params = json!({"a": 1, "b": 2});
        assert!(step.is_binding_valid());
        // 改参数失效
        step.params = json!({"a": 1, "b": 3});
        assert!(!step.is_binding_valid());
        let mut proposal = Proposal {
            title: "p".into(),
            steps: vec![step],
            snapshot_revision: "r1".into(),
            ..Default::default()
        };
        assert!(proposal.invalidate_if_changed("r1"));
        assert_eq!(proposal.status, "invalidated");
    }

    #[test]
    fn snapshot_change_invalidates() {
        let mut step = PlanStep { title: "t".into(), ..Default::default() };
        step.bind();
        let mut proposal = Proposal {
            title: "p".into(),
            steps: vec![step],
            snapshot_revision: "r1".into(),
            status: "validated".into(),
            ..Default::default()
        };
        assert!(!proposal.invalidate_if_changed("r1"));
        assert!(proposal.invalidate_if_changed("r2"));
    }

    #[test]
    fn run_state_machine_and_seq() {
        let mut run = RunRecord::new("r1", "t", ContextEnvelope::default(), 100);
        assert_eq!(run.events[0].seq, 1);
        assert!(run.transition(RunStatus::Executing, 101, "跳步").is_err());
        run.transition(RunStatus::Collecting, 101, "采集").unwrap();
        run.transition(RunStatus::Analyzing, 102, "分析").unwrap();
        run.transition(RunStatus::WaitingApproval, 103, "等审批").unwrap();
        run.transition(RunStatus::Executing, 104, "执行").unwrap();
        // 只读已跑、写步骤未确认时可回等待审批，不假装完成
        assert!(RunStatus::Executing.can_transition_to(RunStatus::WaitingApproval));
        assert!(RunStatus::Verifying.can_transition_to(RunStatus::WaitingApproval));
        run.transition(RunStatus::Unknown, 105, "结果未知").unwrap();
        // unknown 不能直接重试执行，必须先核查
        assert!(run.transition(RunStatus::Executing, 106, "重试").is_err());
        run.transition(RunStatus::Verifying, 106, "核查").unwrap();
        run.transition(RunStatus::Completed, 107, "完成").unwrap();
        assert!(run.status.is_terminal());
        assert!(run.transition(RunStatus::Collecting, 108, "复活").is_err());
        let seqs: Vec<u64> = run.events.iter().map(|e| e.seq).collect();
        assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1));
        assert_eq!(run.events_after(3).len(), run.events.len() - 3);
    }
}
