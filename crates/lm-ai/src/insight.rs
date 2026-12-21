//! AI 辅助诊断（路线图 AI01-05）：SQL 解释/生成/索引建议的证据组装
//! （已观测事实与待验证推断分开）、跨模块时间关联、执行计划审批
//! （换目标原审批失效、取消后可核查剩余任务）、选定材料生成文档/
//! 本地知识库（来源可查、材料可移除）、项目健康摘要（模型不可用时
//! 保留原始巡检结果，发送外部模型前展示数据范围并脱敏）。
//!
//! 本模块只做组装与判定，不直接调模型：提示词经既有 AiClient 发送，
//! 生成的 SQL/命令仍只填入不自动执行（与 lib.rs 既有口径一致）。

use serde::{Deserialize, Serialize};

/// 一条可追溯证据：每个判断必须能跳回对应采样/日志（source_ref）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Evidence {
    pub id: String,
    /// host | database | container | log | slow_query | check | schema | plan
    pub kind: String,
    #[serde(default)]
    pub ts_ms: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    /// 跳转引用：连接 id / 采样时刻 / 日志文件位置等原样透传
    #[serde(default)]
    pub source_ref: String,
}

/// 脱敏（与 lm-monitor alert 同口径的独立实现，避免跨 crate 依赖）：
/// 密码/令牌键值与 IPv4 打码。
pub fn redact_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in text.split_inclusive(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let lower = token.to_ascii_lowercase();
        let sensitive = ["password", "passwd", "token", "secret", "api_key", "apikey", "authorization"]
            .iter()
            .any(|k| lower.contains(k));
        if sensitive && (token.contains('=') || token.contains(':')) {
            let sep = token.find(['=', ':']).unwrap();
            out.push_str(&token[..=sep]);
            out.push_str("***");
            if let Some(last) = token.chars().last() {
                if last.is_whitespace() || last == ',' || last == ';' {
                    out.push(last);
                }
            }
            continue;
        }
        out.push_str(&mask_ipv4(token));
    }
    out
}

fn mask_ipv4(s: &str) -> String {
    let core = s.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() == 4
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        let start = s.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        format!("{}*.*.*.*", &s[..start])
    } else {
        s.to_string()
    }
}

// ---- AI01 SQL 解释 / 生成 / 索引建议 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SqlInsightInput {
    pub sql: String,
    /// 表结构文本（DDL/列清单），用户选定后才传入
    #[serde(default)]
    pub schema: String,
    /// 执行计划文本（EXPLAIN 输出）
    #[serde(default)]
    pub plan: String,
    /// 慢查询样本摘要
    #[serde(default)]
    pub slow_samples: Vec<String>,
    /// 已有索引列（每项 "表名:列1,列2"），用于索引建议去重
    #[serde(default)]
    pub existing_indexes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SqlInsight {
    pub system_prompt: String,
    pub user_prompt: String,
    /// 已观测事实（来自输入材料，可直接引用）
    pub facts: Vec<String>,
    /// 待验证推断（启发式产生，必须标注待验证）
    pub inferences: Vec<String>,
    /// 发送给模型前的数据范围说明
    pub data_scope: Vec<String>,
}

/// 从 WHERE/JOIN ON 中粗提取过滤列（启发式，仅作待验证推断的依据）。
fn filter_columns(sql: &str) -> Vec<String> {
    let lower = sql.to_lowercase();
    let mut cols = Vec::new();
    for kw in ["where", " and ", " or ", " on "] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(kw) {
            let rest = &sql[start + pos + kw.len()..];
            let col: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
                .collect();
            let col = col.rsplit('.').next().unwrap_or("").to_string();
            if !col.is_empty()
                && col.chars().next().map_or(false, |c| c.is_alphabetic() || c == '_')
                && !cols.contains(&col)
            {
                cols.push(col);
            }
            start += pos + kw.len();
        }
    }
    cols
}

pub fn build_sql_insight(input: &SqlInsightInput) -> SqlInsight {
    let mut facts = Vec::new();
    let mut inferences = Vec::new();
    let mut scope = vec![format!("SQL 文本 {} 字符", input.sql.chars().count())];
    if !input.schema.trim().is_empty() {
        facts.push("已提供表结构材料".into());
        scope.push(format!("表结构 {} 字符", input.schema.chars().count()));
    }
    if !input.plan.trim().is_empty() {
        facts.push("已提供执行计划材料".into());
        scope.push(format!("执行计划 {} 字符", input.plan.chars().count()));
        let plan_lower = input.plan.to_lowercase();
        if plan_lower.contains("seq scan") || plan_lower.contains("type: all") || plan_lower.contains("full table") {
            inferences.push("执行计划疑似全表扫描，待结合行数与选择性验证".into());
        }
    }
    if !input.slow_samples.is_empty() {
        facts.push(format!("慢查询样本 {} 条", input.slow_samples.len()));
        scope.push(format!("慢查询样本 {} 条", input.slow_samples.len()));
    }
    let indexed: Vec<String> = input
        .existing_indexes
        .iter()
        .flat_map(|ix| {
            ix.split(':').nth(1).unwrap_or("").split(',').map(|c| c.trim().to_lowercase()).collect::<Vec<_>>()
        })
        .collect();
    for col in filter_columns(&input.sql) {
        if !indexed.contains(&col.to_lowercase()) {
            inferences.push(format!(
                "过滤列 {col} 未见于已提供索引列清单，可能缺索引（待验证：确认选择性与现有索引全集）"
            ));
        }
    }
    let system_prompt = "你是数据库性能诊断助手。回答必须分三段：已观测事实（只能引用材料）、\
        待验证推断（标注需如何验证）、建议（生成的 SQL 只供人工确认，不自动执行）。\
        材料不足时明确说缺什么，不编造表结构与指标。"
        .to_string();
    let mut user_prompt = format!("SQL：\n{}\n", redact_text(&input.sql));
    if !input.schema.trim().is_empty() {
        user_prompt.push_str(&format!("\n表结构：\n{}\n", redact_text(&input.schema)));
    }
    if !input.plan.trim().is_empty() {
        user_prompt.push_str(&format!("\n执行计划：\n{}\n", redact_text(&input.plan)));
    }
    for s in &input.slow_samples {
        user_prompt.push_str(&format!("\n慢查询样本：{}\n", redact_text(s)));
    }
    user_prompt.push_str("\n请解释这条 SQL、给出优化后查询与索引建议，并区分事实与推断。");
    SqlInsight { system_prompt, user_prompt, facts, inferences, data_scope: scope }
}

// ---- AI02 时间关联 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Correlation {
    pub window_from_ms: i64,
    pub window_to_ms: i64,
    pub evidence_ids: Vec<String>,
    pub kinds: Vec<String>,
    pub judgment: String,
    /// 证据不足时还缺什么（为空表示证据链完整）
    pub missing: Vec<String>,
}

/// 把主机异常/数据库指标/容器退出/日志按时间窗聚类；每簇给出判断与
/// 证据 id（可跳转），种类不足 2 类时明确说明还缺什么。
pub fn correlate_timeline(events: &[Evidence], window_ms: i64) -> Vec<Correlation> {
    let mut timed: Vec<&Evidence> = events.iter().filter(|e| e.ts_ms.is_some()).collect();
    timed.sort_by_key(|e| e.ts_ms.unwrap());
    let mut clusters: Vec<Vec<&Evidence>> = Vec::new();
    for e in timed {
        match clusters.last_mut() {
            Some(last) if e.ts_ms.unwrap() - last.last().unwrap().ts_ms.unwrap() <= window_ms.max(0) => {
                last.push(e)
            }
            _ => clusters.push(vec![e]),
        }
    }
    clusters
        .into_iter()
        .map(|cluster| {
            let mut kinds: Vec<String> = cluster.iter().map(|e| e.kind.clone()).collect();
            kinds.sort();
            kinds.dedup();
            let mut missing = Vec::new();
            for want in ["host", "database", "container", "log"] {
                if !kinds.iter().any(|k| k == want) {
                    missing.push(match want {
                        "host" => "缺同一时间段主机指标".to_string(),
                        "database" => "缺数据库指标/慢查询".to_string(),
                        "container" => "缺容器状态/退出记录".to_string(),
                        _ => "缺对应日志片段".to_string(),
                    });
                }
            }
            let judgment = if kinds.len() >= 2 {
                format!(
                    "{} 类证据在时间窗内共现（{}），疑似相关，需结合证据逐项确认因果",
                    kinds.len(),
                    cluster.iter().map(|e| e.title.as_str()).collect::<Vec<_>>().join("；")
                )
            } else {
                format!("仅 {} 类证据，证据不足以关联判断", kinds.len())
            };
            Correlation {
                window_from_ms: cluster.first().unwrap().ts_ms.unwrap(),
                window_to_ms: cluster.last().unwrap().ts_ms.unwrap(),
                evidence_ids: cluster.iter().map(|e| e.id.clone()).collect(),
                kinds,
                judgment,
                missing,
            }
        })
        .collect()
}

// ---- AI03 执行计划审批 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanStep {
    pub id: String,
    pub target: String,
    pub action: String,
    pub impact_scope: String,
    /// 可恢复性说明（回滚/快照/不可恢复）
    pub recoverable: String,
    /// pending | approved | rejected
    #[serde(default = "pending")]
    pub approval: String,
}
fn pending() -> String {
    "pending".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApprovalPlan {
    pub steps: Vec<PlanStep>,
    /// 目标+动作+影响范围指纹：任一变更指纹即变，原审批失效
    pub fingerprint: String,
}

fn fingerprint(steps: &[PlanStep]) -> String {
    // FNV-1a：仅作变更检测，不作安全用途
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for s in steps {
        for b in format!("{}|{}|{}|{};", s.target, s.action, s.impact_scope, s.recoverable).bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

pub fn build_approval_plan(steps: Vec<PlanStep>) -> ApprovalPlan {
    let fp = fingerprint(&steps);
    ApprovalPlan { steps, fingerprint: fp }
}

/// 审批是否仍有效：当前计划指纹与审批时一致，且每步已批准。
/// 更换目标/动作/范围后指纹变化，原审批自动失效。
pub fn approval_still_valid(approved: &ApprovalPlan, current_steps: &[PlanStep]) -> bool {
    approved.fingerprint == fingerprint(current_steps)
        && approved.steps.iter().all(|s| s.approval == "approved")
}

/// 取消后核查剩余任务：已完成之外的步骤（含未批准）逐项列出。
pub fn remaining_after_cancel(plan: &ApprovalPlan, completed_ids: &[String]) -> Vec<PlanStep> {
    plan.steps
        .iter()
        .filter(|s| !completed_ids.contains(&s.id))
        .cloned()
        .collect()
}

// ---- AI04 文档 / 本地知识库 ----
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Material {
    pub id: String,
    /// schema | incident | check_report | note
    pub kind: String,
    pub title: String,
    pub content: String,
    /// 来源（连接/报告 id/文件路径），生成文档时标注
    pub source: String,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KnowledgeBase {
    #[serde(default)]
    pub materials: Vec<Material>,
}

impl KnowledgeBase {
    pub fn add(&mut self, material: Material) {
        if let Some(existing) = self.materials.iter_mut().find(|m| m.id == material.id) {
            *existing = material;
        } else {
            self.materials.push(material);
        }
    }
    /// 移除材料：后续生成不再包含，来源清单同步消失。
    pub fn remove(&mut self, material_id: &str) -> bool {
        let before = self.materials.len();
        self.materials.retain(|m| m.id != material_id);
        self.materials.len() != before
    }
    pub fn sources(&self) -> Vec<String> {
        self.materials.iter().map(|m| format!("{}（{}）", m.title, m.source)).collect()
    }
    /// 仅用用户选定的材料生成文档，每节标注来源；未选定材料不进文档。
    pub fn generate_doc(&self, title: &str) -> String {
        let mut md = format!("# {}\n\n", redact_text(title));
        let selected: Vec<&Material> = self.materials.iter().filter(|m| m.selected).collect();
        if selected.is_empty() {
            md.push_str("（未选定任何材料，未生成内容）\n");
            return md;
        }
        for m in &selected {
            md.push_str(&format!(
                "## {}\n\n> 来源：{} · 类型：{}\n\n{}\n\n",
                redact_text(&m.title),
                redact_text(&m.source),
                m.kind,
                redact_text(&m.content)
            ));
        }
        md.push_str("## 材料来源清单\n\n");
        for m in &selected {
            md.push_str(&format!("- {}（{}）\n", redact_text(&m.title), redact_text(&m.source)));
        }
        md
    }
}

// ---- AI05 健康摘要 ----
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HealthSummaryInput {
    pub project_name: String,
    /// 原始巡检结论行（模型不可用时原样保留）
    #[serde(default)]
    pub check_lines: Vec<String>,
    #[serde(default)]
    pub problem_count: usize,
    #[serde(default)]
    pub unknown_count: usize,
    /// 变化趋势行（新增/持续/已恢复）
    #[serde(default)]
    pub trend_lines: Vec<String>,
    #[serde(default)]
    pub todo_items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HealthSummary {
    pub summary: String,
    /// true 表示模型不可用、摘要由原始巡检结果本地拼装
    pub model_fallback: bool,
    pub raw_check_lines: Vec<String>,
    /// 发送外部模型前展示的数据范围（脱敏口径）
    pub data_scope: Vec<String>,
    pub redacted_preview: String,
}

/// 生成健康摘要：有模型文本用模型文本；模型不可用时本地拼装且
/// 原始巡检结果完整保留。data_scope/预览供发送前确认。
pub fn summarize_health(input: &HealthSummaryInput, model_text: Option<&str>) -> HealthSummary {
    let raw: Vec<String> = input.check_lines.iter().map(|l| redact_text(l)).collect();
    let data_scope = vec![
        format!("项目名：{}", input.project_name),
        format!("巡检结论 {} 行（已脱敏）", input.check_lines.len()),
        format!("趋势 {} 行、待处理 {} 项", input.trend_lines.len(), input.todo_items.len()),
        "不发送连接凭据、密码与令牌".to_string(),
    ];
    let preview = redact_text(&format!(
        "项目 {}：问题 {}、未知 {}\n{}\n趋势：{}\n待处理：{}",
        input.project_name,
        input.problem_count,
        input.unknown_count,
        raw.join("\n"),
        input.trend_lines.join("；"),
        input.todo_items.join("；")
    ));
    match model_text {
        Some(text) if !text.trim().is_empty() => HealthSummary {
            summary: text.to_string(),
            model_fallback: false,
            raw_check_lines: raw,
            data_scope,
            redacted_preview: preview,
        },
        _ => {
            let mut summary = format!(
                "项目 {} 健康摘要（模型不可用，基于原始巡检结果）：问题 {} 个、未知 {} 项。",
                input.project_name, input.problem_count, input.unknown_count
            );
            if !input.trend_lines.is_empty() {
                summary.push_str(&format!("\n变化趋势：{}", input.trend_lines.join("；")));
            }
            if !input.todo_items.is_empty() {
                summary.push_str(&format!("\n待处理：{}", input.todo_items.join("；")));
            }
            HealthSummary {
                summary,
                model_fallback: true,
                raw_check_lines: raw,
                data_scope,
                redacted_preview: preview,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai01_facts_vs_inferences_and_scope() {
        let insight = build_sql_insight(&SqlInsightInput {
            sql: "SELECT * FROM orders WHERE user_id = 1 AND status = 'x'".into(),
            schema: "orders(id, user_id, status)".into(),
            plan: "Seq Scan on orders".into(),
            slow_samples: vec!["avg 900ms password=abc".into()],
            existing_indexes: vec!["orders:user_id".into()],
        });
        assert!(insight.facts.iter().any(|f| f.contains("表结构")));
        assert!(insight.inferences.iter().any(|i| i.contains("status") && i.contains("待验证")));
        assert!(!insight.inferences.iter().any(|i| i.contains("user_id 未见")));
        assert!(insight.inferences.iter().any(|i| i.contains("全表扫描")));
        assert!(!insight.user_prompt.contains("password=abc"), "提示词脱敏");
        assert!(insight.data_scope.iter().any(|s| s.contains("慢查询样本")));
    }

    #[test]
    fn ai02_correlation_with_missing_evidence() {
        let ev = |id: &str, kind: &str, ts: i64| Evidence {
            id: id.into(), kind: kind.into(), ts_ms: Some(ts),
            title: format!("{kind}异常"), detail: String::new(), source_ref: format!("ref:{id}"),
        };
        let clusters = correlate_timeline(
            &[ev("1", "host", 0), ev("2", "database", 60_000), ev("3", "container", 120_000),
              ev("4", "log", 10_000_000)],
            300_000,
        );
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].evidence_ids, vec!["1", "2", "3"]);
        assert_eq!(clusters[0].missing.len(), 1, "只缺日志");
        assert!(clusters[1].judgment.contains("证据不足"));
        assert_eq!(clusters[1].missing.len(), 3);
    }

    #[test]
    fn ai03_approval_invalid_after_target_change_and_cancel_remaining() {
        let step = |id: &str, target: &str, approval: &str| PlanStep {
            id: id.into(), target: target.into(), action: "重启容器".into(),
            impact_scope: "单容器".into(), recoverable: "可回滚旧镜像".into(),
            approval: approval.into(),
        };
        let plan = build_approval_plan(vec![step("s1", "host-a", "approved"), step("s2", "host-a", "approved")]);
        assert!(approval_still_valid(&plan, &plan.steps.clone()));
        // 更换目标后原审批失效
        let changed = vec![step("s1", "host-b", "approved"), step("s2", "host-a", "approved")];
        assert!(!approval_still_valid(&plan, &changed));
        // 未批准不算有效
        let pending = build_approval_plan(vec![step("s1", "host-a", "pending")]);
        assert!(!approval_still_valid(&pending, &pending.steps.clone()));
        let remaining = remaining_after_cancel(&plan, &["s1".into()]);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "s2");
    }

    #[test]
    fn ai04_doc_only_selected_with_sources_and_removal() {
        let mut kb = KnowledgeBase::default();
        kb.add(Material { id: "m1".into(), kind: "schema".into(), title: "orders 表".into(),
                          content: "id 主键".into(), source: "连接 生产主库".into(), selected: true });
        kb.add(Material { id: "m2".into(), kind: "incident".into(), title: "故障记录".into(),
                          content: "不应出现".into(), source: "工单 1".into(), selected: false });
        let doc = kb.generate_doc("数据库文档");
        assert!(doc.contains("orders 表") && doc.contains("来源：连接 生产主库"));
        assert!(!doc.contains("不应出现"));
        assert_eq!(kb.sources().len(), 2);
        assert!(kb.remove("m1"));
        assert!(!kb.generate_doc("数据库文档").contains("orders 表"));
        assert_eq!(kb.sources().len(), 1);
    }

    #[test]
    fn ai05_fallback_keeps_raw_and_preview_redacted() {
        let input = HealthSummaryInput {
            project_name: "灵萌".into(),
            check_lines: vec!["CPU 92% host 10.0.0.1 password=x".into(), "连接数正常".into()],
            problem_count: 1, unknown_count: 1,
            trend_lines: vec!["新增 1、持续 0、已恢复 2".into()],
            todo_items: vec!["处理 CPU 高".into()],
        };
        let s = summarize_health(&input, None);
        assert!(s.model_fallback);
        assert_eq!(s.raw_check_lines.len(), 2, "原始巡检结果保留");
        assert!(s.summary.contains("模型不可用"));
        assert!(!s.redacted_preview.contains("10.0.0.1"));
        assert!(!s.redacted_preview.contains("password=x"));
        assert!(s.data_scope.iter().any(|d| d.contains("不发送连接凭据")));
        let s2 = summarize_health(&input, Some("模型摘要"));
        assert!(!s2.model_fallback);
        assert_eq!(s2.summary, "模型摘要");
        assert_eq!(s2.raw_check_lines.len(), 2);
    }
}
