//! AI 全域融合 Orchestrator（实施路线第 5 节）。
//!
//! - [`types`]：ContextEnvelope/Evidence/Diagnosis/Recommendation/
//!   Proposal/PlanStep/Verification/RunSummary DTO 与 Run 状态机；
//! - [`policy`]：Incident 指纹去重冷却、模型路由、用量预算、出站脱敏预览；
//! - [`tools_catalog`]：领域工具目录（schema/side_effect/timeout/
//!   size limits/idempotency 声明，场景内只暴露相关工具）；
//! - [`journal`]：RunJournal/KnowledgeBase/UsageLedger 持久化。
//!
//! 本模块只做合同与确定性判定，不直接执行写操作：AI 输出仅提案，
//! 执行必须经真实审批绑定冻结计划（params_hash + snapshot_revision）。

pub mod journal;
pub mod policy;
pub mod tools_catalog;
pub mod types;

pub use journal::{KnowledgeBase, KnowledgeEntry, RunJournal, UsageLedger};
pub use policy::{
    incident_fingerprint, normalize_incident_title, outbound_preview, redact_outbound,
    route_model, Incident, IncidentIngest, IncidentRegistry, ModelTier, OutboundPreview,
    RedactionHit, RoutingDecision, UsageBudget, UsageRecord,
};
pub use tools_catalog::{
    find_tool, known_scenes, tool_catalog, tools_for_scene, validate_tool_call, DomainTool,
};
pub use types::{
    canonical_json, fingerprint_hex, Consent, ContextEnvelope, Diagnosis, Evidence, Fact,
    Hypothesis, PlanStep, Proposal, Recommendation, RiskLevel, RunEvent, RunRecord, RunStatus,
    RunSummary, Selection, TimeRange, Verification, VerificationResult,
};
