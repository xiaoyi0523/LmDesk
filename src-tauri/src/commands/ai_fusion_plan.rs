//! AI 融合计划执行闭环：校验绑定哈希后执行 run 上落的 proposal。
//! 只读步骤复用现有只读能力真执行（证据复采/任务证据/本机采样/
//! AiToolExecutor 只读工具），未接通的如实 skipped；写步骤必须
//! requires_approval 且只接受 confirmed_step_ids 已确认标记，
//! 无回滚方案或无已接通写执行器时如实 failed，绝不假成功。
//! 全程记审计与 RunJournal 状态
//! WaitingApproval -> Executing -> Verifying -> Completed/Partial/
//! Failed（写步骤未确认且无失败时回 WaitingApproval 等确认），
//! 执行后复采证据验证。

use crate::commands::ai_fusion::{journal, now_ms};
use crate::commands::ai_fusion_collect::collect_evidence;
use crate::commands::ai_tools::AiToolExecutor;
use crate::commands::safety_tasks::audit_event;
use crate::*;
use lm_ai::orchestrator::*;
use lm_ai::{ApprovalDecision, ToolExecutor};
use serde_json::json;
use std::collections::HashSet;

fn audit(state: &AppState, action: &str, result: lm_core::AuditResult, run_id: &str, detail: &str) {
    audit_event(
        state,
        "ai_fusion",
        action,
        result,
        run_id,
        &redact_outbound(detail).0,
    );
}

fn truncate_detail(text: &str) -> String {
    let redacted = redact_outbound(text).0;
    let mut out: String = redacted.chars().take(2000).collect();
    if redacted.chars().count() > 2000 {
        out.push_str("…（已截断）");
    }
    out
}

enum StepExec {
    Done(String),
    Failed(String),
    Skipped(String),
}

/// 经 AiToolExecutor 执行只读工具：审批判定非 Direct 直接拒绝，
/// 按工具目录 timeout 限时，结果脱敏截断后回填。
async fn execute_via_executor(
    executor: &AiToolExecutor,
    tool: &DomainTool,
    name: &str,
    args: serde_json::Value,
) -> StepExec {
    match executor.approval(name, &args) {
        ApprovalDecision::Direct => {}
        ApprovalDecision::Approve(reason) => {
            return StepExec::Skipped(format!(
                "执行器审批判定需确认（{reason}），只读计划未执行该步"
            ));
        }
        ApprovalDecision::Block(reason) => {
            return StepExec::Failed(format!("执行器拦截：{reason}"));
        }
    }
    let timeout = std::time::Duration::from_millis(tool.timeout_ms.max(1));
    match tokio::time::timeout(timeout, executor.execute(name, &args)).await {
        Ok(Ok(outcome)) if outcome.is_error => {
            StepExec::Failed(truncate_detail(&outcome.content))
        }
        Ok(Ok(outcome)) => StepExec::Done(truncate_detail(&outcome.content)),
        Ok(Err(e)) => StepExec::Failed(truncate_detail(&e)),
        Err(_) => StepExec::Failed(format!("工具 {name} 执行超时（{}ms）", tool.timeout_ms)),
    }
}

/// 只读步骤真执行：能复用现有能力的真跑，未接通的如实 skipped。
async fn execute_read_step(
    state: &AppState,
    ctx: &ContextEnvelope,
    step: &PlanStep,
    executor: &AiToolExecutor,
) -> StepExec {
    let tool = match find_tool(&step.tool) {
        Some(tool) => tool,
        None => return StepExec::Failed(format!("未知领域工具：{}，未执行", step.tool)),
    };
    if tool.side_effect != "read" && tool.side_effect != "none" {
        return StepExec::Failed(format!(
            "工具 {} 目录声明 side_effect={}，不是只读工具，拒绝按只读执行",
            step.tool, tool.side_effect
        ));
    }
    let asset_id = if !step.asset_id.is_empty() {
        step.asset_id.clone()
    } else {
        step.params["asset_id"].as_str().unwrap_or("").to_string()
    };
    match step.tool.as_str() {
        "incident_evidence" => {
            let collected = collect_evidence(state, ctx);
            let usable = collected.evidence.iter().filter(|e| e.is_usable()).count();
            let ids: Vec<&str> = collected
                .evidence
                .iter()
                .filter(|e| e.is_usable())
                .take(20)
                .map(|e| e.id.as_str())
                .collect();
            StepExec::Done(format!(
                "复采证据 {} 条（可用 {} 条，去重 {} 条）：{}",
                collected.evidence.len(),
                usable,
                collected.deduplicated,
                ids.join("、")
            ))
        }
        "task_run_evidence" => {
            let task_id = step.params["run_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&step.resource_id)
                .to_string();
            if task_id.is_empty() {
                return StepExec::Failed("task_run_evidence 缺少 run_id/resource_id".into());
            }
            // 按 id 直查，不全局截取后查找（A02）
            match with_store_state(state, |store| {
                store.task_get(&task_id).map_err(friendly)
            }) {
                Ok(Some(t)) => StepExec::Done(truncate_detail(&format!(
                    "任务 {} 状态 {}：{} {}",
                    t.id,
                    t.status.as_str(),
                    t.title,
                    t.error
                ))),
                Ok(None) => StepExec::Failed(format!("任务不存在或已被清理：{task_id}")),
                Err(e) => StepExec::Failed(format!("任务证据不可用：{e}")),
            }
        }
        "verification_check" => {
            let kind = step.params["kind"].as_str().unwrap_or("");
            if kind.contains("offline") || kind.contains("health") {
                let collected = collect_evidence(state, ctx);
                let still_offline = collected.evidence.iter().any(|e| {
                    e.source == "health"
                        && e.kind == "offline"
                        && (asset_id.is_empty() || e.asset_id == asset_id)
                });
                if still_offline {
                    StepExec::Failed("复采仍有资产离线".into())
                } else {
                    StepExec::Done("复采未再发现离线资产".into())
                }
            } else {
                StepExec::Skipped(format!(
                    "验证类型 {kind} 未接通自动检查，未执行（执行后复采验证仍会判定）"
                ))
            }
        }
        "schedule_action_catalog" => {
            let names: Vec<String> = tools_for_scene("automation")
                .iter()
                .map(|t| t.name.clone())
                .collect();
            StepExec::Done(format!(
                "automation 场景融合工具目录 {} 个：{}",
                names.len(),
                names.join("、")
            ))
        }
        "host_diagnostics" if asset_id.is_empty() || asset_id == "local" => {
            match state.monitor.sample_local(lm_monitor::SampleOptions {
                include_processes: false,
                process_limit: 0,
                sort: lm_monitor::ProcessSort::Cpu,
            }) {
                Ok(sample) => StepExec::Done(format!(
                    "本机采样：CPU {:.1}%，内存 {:.1}%，进程 {} 个，负载 {:?}",
                    sample.cpu_usage_percent,
                    sample.memory.used_percent,
                    sample.process_count,
                    sample.load_average
                )),
                Err(e) => StepExec::Failed(format!("本机采样失败：{e}")),
            }
        }
        "host_diagnostics" => {
            execute_via_executor(executor, &tool, "server_metrics", json!({"asset_id": asset_id}))
                .await
        }
        "db_schema_summary" => {
            execute_via_executor(
                executor,
                &tool,
                "list_db_objects",
                json!({"asset_id": asset_id, "schema": step.params["db"].as_str().unwrap_or("")}),
            )
            .await
        }
        "db_explain_readonly" => {
            let sql = step.params["sql"].as_str().unwrap_or("").trim();
            let lower = sql.to_ascii_lowercase();
            if !(lower.starts_with("select") || lower.starts_with("with")) {
                return StepExec::Failed(
                    "db_explain_readonly 只接受 SELECT/WITH 只读语句，未执行".into(),
                );
            }
            execute_via_executor(
                executor,
                &tool,
                "execute_sql",
                json!({"asset_id": asset_id, "sql": format!("EXPLAIN {sql}")}),
            )
            .await
        }
        "docker_health_snapshot" => {
            let container = step.params["container_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&step.resource_id);
            execute_via_executor(
                executor,
                &tool,
                "docker_logs",
                json!({
                    "asset_id": asset_id,
                    "container_id": container,
                    "tail": step.params["tail_lines"].as_u64().unwrap_or(200),
                }),
            )
            .await
        }
        "docker_inspect_summary" => {
            execute_via_executor(
                executor,
                &tool,
                "docker_list",
                json!({"asset_id": asset_id, "kind": "containers"}),
            )
            .await
        }
        other => StepExec::Skipped(format!(
            "工具 {other} 尚未接通执行器，未执行（如实标注，不假成功）"
        )),
    }
}

#[tauri::command]
pub(crate) async fn ai_fusion_plan_execute(
    state: State<'_, AppState>,
    run_id: String,
    proposal: Option<Proposal>,
    confirmed_step_ids: Option<Vec<String>>,
    approval_note: Option<String>,
) -> Result<serde_json::Value, String> {
    let state = state.inner().clone();
    let confirmed: HashSet<String> = confirmed_step_ids.unwrap_or_default().into_iter().collect();
    let mut run = journal()
        .get(&run_id)?
        .ok_or_else(|| format!("run 不存在：{run_id}"))?;
    let stored = run
        .proposal
        .clone()
        .ok_or_else(|| "run 上没有已生成的计划提案，先运行诊断生成计划".to_string())?;
    if stored.steps.is_empty() {
        return Err("计划没有步骤".to_string());
    }
    if run.status != RunStatus::WaitingApproval {
        return Err(format!(
            "run 当前状态 {}，只有 waiting_approval 可执行计划",
            run.status.as_str()
        ));
    }
    // 调用方回传的 proposal 必须与落 run 的绑定一致，防执行时偷换参数
    if let Some(passed) = &proposal {
        if !passed.id.is_empty() && passed.id != stored.id {
            return Err("回传 proposal id 与 run 上计划不一致，拒绝执行".to_string());
        }
        if passed.steps.len() != stored.steps.len()
            || passed.steps.iter().zip(stored.steps.iter()).any(|(a, b)| {
                a.id != b.id
                    || a.params_hash != b.params_hash
                    || a.tool != b.tool
                    || a.asset_id != b.asset_id
                    || a.resource_id != b.resource_id
                    || a.risk != b.risk
                    || a.side_effect != b.side_effect
                    || a.rollback != b.rollback
            })
        {
            return Err("回传 proposal 步骤绑定与 run 上计划不一致，拒绝执行".to_string());
        }
    }
    // 绑定哈希与快照/有效期校验：任一失效整单拒绝并留痕
    let invalid: Vec<String> = stored
        .steps
        .iter()
        .filter(|s| !s.is_binding_valid())
        .map(|s| s.id.clone())
        .collect();
    let snapshot_changed = !stored.snapshot_revision.is_empty()
        && !run.context.snapshot_revision.is_empty()
        && stored.snapshot_revision != run.context.snapshot_revision;
    let expired = stored.expires_at_ms > 0 && stored.expires_at_ms < now_ms();
    if !invalid.is_empty() || snapshot_changed || expired {
        let reason = if expired {
            "计划已过期，需重新诊断生成".to_string()
        } else if snapshot_changed {
            "计划绑定快照版本已变化，需重新生成并审批".to_string()
        } else {
            format!("步骤 {} 参数绑定哈希失效，需重新生成并审批", invalid.join("、"))
        };
        run.append_event(now_ms(), "error", reason.clone(), json!({"proposal_id": stored.id}));
        journal().save(&mut run)?;
        audit(&state, "plan_execute_rejected", lm_core::AuditResult::Failed, &run.id, &reason);
        return Err(reason);
    }

    let approval_step_ids: Vec<String> = stored
        .steps
        .iter()
        .filter(|s| step_requires_approval(s))
        .map(|s| s.id.clone())
        .collect();
    // A07 审批前重读关键状态：目标资产当前存在性，变化要求重预览
    if let Ok(assets) = with_store_state(&state, |store| store.list(None).map_err(friendly)) {
        for step in &stored.steps {
            if step.asset_id.trim().is_empty() {
                continue;
            }
            match assets.iter().find(|a| a.id == step.asset_id) {
                None => {
                    return Err(format!(
                        "步骤 {} 目标资产 {} 当前不存在（可能已删除），状态已变化，请重新预览计划",
                        step.id, step.asset_id
                    ))
                }
                Some(a) if a.deleted_at.is_some() => {
                    return Err(format!(
                        "步骤 {} 目标资产 {} 已删除，状态已变化，请重新预览计划",
                        step.id, a.name
                    ))
                }
                _ => {}
            }
        }
    }
    // A06 原子认领：expected_revision 条件 + 幂等执行 ID，
    // 双击/两窗口同时执行只认领一次，后到者明确报错不重复执行。
    let mut confirmed_sorted: Vec<&String> = confirmed.iter().collect();
    confirmed_sorted.sort();
    let execution_id = format!(
        "exec-{}",
        fingerprint_hex(&format!(
            "{}|{}|{}|{:?}",
            run.id, stored.id, run.revision, confirmed_sorted
        ))
    );
    let (claimed, fresh) =
        journal().claim_execution(&run.id, run.revision, &execution_id, now_ms())?;
    if !fresh {
        return Err(format!(
            "该执行请求已认领（execution_id={execution_id}，run 状态 {}），不重复执行",
            claimed.status.as_str()
        ));
    }
    run = claimed;
    if let Some(p) = run.proposal.as_mut() {
        if approval_step_ids.iter().all(|id| confirmed.contains(id)) && !approval_step_ids.is_empty() {
            p.status = "approved".to_string();
        }
    }
    run.append_event(
        now_ms(),
        "execution",
        format!(
            "执行计划 {} 步，已确认步骤 {:?}",
            stored.steps.len(),
            confirmed.iter().collect::<Vec<_>>()
        ),
        json!({
            "proposal_id": stored.id,
            "confirmed_step_ids": confirmed.iter().collect::<Vec<_>>(),
            "approval_note": approval_note.clone().unwrap_or_default(),
        }),
    );
    journal().save(&mut run)?;
    audit(
        &state,
        "plan_execute_start",
        lm_core::AuditResult::Completed,
        &run.id,
        &format!(
            "计划 {} 开始执行：{} 步，需确认 {:?}，已确认 {:?}",
            stored.id,
            stored.steps.len(),
            approval_step_ids,
            confirmed.iter().collect::<Vec<_>>()
        ),
    );

    let assets = with_store_state(&state, |store| store.list(None).map_err(friendly))
        .unwrap_or_default();
    let executor = AiToolExecutor::new(state.clone(), assets, 200);
    let ctx = run.context.clone();
    let before_evidence = run.evidence.clone();
    let mut outcomes: Vec<StepOutcome> = Vec::new();
    let mut steps: Vec<PlanStep> = stored.steps.clone();
    steps.sort_by_key(|s| s.order);
    for step in &steps {
        let outcome = match classify_step(step, &confirmed) {
            StepGate::AwaitingApproval => {
                audit(
                    &state,
                    "plan_step_awaiting_approval",
                    lm_core::AuditResult::Partial,
                    &run.id,
                    &format!("步骤 {}（{}）需确认未确认，跳过未执行", step.id, step.title),
                );
                StepOutcome {
                    step_id: step.id.clone(),
                    status: "skipped".into(),
                    reason: "requires_approval".into(),
                    detail: "写/高风险步骤未确认（confirmed_step_ids 未包含），未执行".into(),
                    evidence_ids: Vec::new(),
                }
            }
            StepGate::Manual => StepOutcome {
                step_id: step.id.clone(),
                status: "skipped".into(),
                reason: "manual".into(),
                detail: "草稿/人工步骤无自动执行器，需人工完成，未自动执行".into(),
                evidence_ids: Vec::new(),
            },
            StepGate::Approved => {
                // 已确认的写步骤：无回滚方案拒绝；有回滚但无已接通
                // 写执行器同样如实 failed，绝不假成功
                let detail = if step.rollback.trim().is_empty() {
                    format!(
                        "步骤 {} 已确认但缺少回滚方案，拒绝执行写操作",
                        step.id
                    )
                } else if step.tool.trim().is_empty() {
                    format!("步骤 {} 已确认但未绑定工具，无自动写执行器，未执行", step.id)
                } else {
                    format!(
                        "步骤 {} 已确认，但工具 {} 无已批准的写执行路径，未执行",
                        step.id, step.tool
                    )
                };
                audit(
                    &state,
                    "plan_step_write_not_executed",
                    lm_core::AuditResult::Failed,
                    &run.id,
                    &detail,
                );
                StepOutcome {
                    step_id: step.id.clone(),
                    status: "failed".into(),
                    reason: "no_executor".into(),
                    detail,
                    evidence_ids: Vec::new(),
                }
            }
            StepGate::ReadOnly => match execute_read_step(&state, &ctx, step, &executor).await {
                StepExec::Done(detail) => StepOutcome {
                    step_id: step.id.clone(),
                    status: "executed".into(),
                    reason: String::new(),
                    detail,
                    evidence_ids: Vec::new(),
                },
                StepExec::Failed(detail) => StepOutcome {
                    step_id: step.id.clone(),
                    status: "failed".into(),
                    reason: "error".into(),
                    detail,
                    evidence_ids: Vec::new(),
                },
                StepExec::Skipped(detail) => StepOutcome {
                    step_id: step.id.clone(),
                    status: "skipped".into(),
                    reason: "no_executor".into(),
                    detail,
                    evidence_ids: Vec::new(),
                },
            },
        };
        run.append_event(
            now_ms(),
            "execution",
            format!("步骤 {} {}", outcome.step_id, outcome.status),
            json!({"outcome": outcome.clone()}),
        );
        outcomes.push(outcome);
    }
    journal().save(&mut run)?;

    // 执行后复采证据验证
    run.transition(RunStatus::Verifying, now_ms(), "复采证据验证执行效果")?;
    let after = collect_evidence(&state, &ctx);
    let verifications = verify_against(&before_evidence, &after.evidence, &stored, now_ms());
    run.append_event(
        now_ms(),
        "verification",
        format!(
            "复采证据 {} 条，验证 {} 项（passed {} / failed {} / unknown {}）",
            after.evidence.len(),
            verifications.len(),
            verifications.iter().filter(|v| v.status == "passed").count(),
            verifications.iter().filter(|v| v.status == "failed").count(),
            verifications.iter().filter(|v| v.status == "unknown").count()
        ),
        json!({"verifications": verifications}),
    );
    run.evidence = after.evidence.clone();

    let final_status = final_run_status(&outcomes, &verifications);
    let executed = outcomes.iter().filter(|o| o.status == "executed").count();
    let failed = outcomes.iter().filter(|o| o.status == "failed").count();
    let skipped = outcomes.iter().filter(|o| o.status == "skipped").count();
    let summary_text = format!(
        "计划执行：{} 步执行、{} 步失败、{} 步跳过；最终状态 {}",
        executed,
        failed,
        skipped,
        final_status.as_str()
    );
    if let Some(p) = run.proposal.as_mut() {
        p.status = match final_status {
            RunStatus::Completed => "executed".to_string(),
            RunStatus::WaitingApproval => "waiting_approval".to_string(),
            RunStatus::Failed => "failed".to_string(),
            _ => "partial".to_string(),
        };
    }
    run.transition(final_status, now_ms(), summary_text.clone())?;
    let mut summary = run.build_summary(now_ms(), summary_text.clone());
    summary.verifications = verifications.clone();
    summary.remaining_risks = outcomes
        .iter()
        .filter(|o| o.status != "executed")
        .map(|o| format!("步骤 {} {}：{}", o.step_id, o.status, o.detail))
        .collect();
    run.summary = Some(summary);
    journal().save(&mut run)?;
    audit(
        &state,
        "plan_execute_finish",
        match final_status {
            RunStatus::Completed => lm_core::AuditResult::Completed,
            RunStatus::Failed => lm_core::AuditResult::Failed,
            _ => lm_core::AuditResult::Partial,
        },
        &run.id,
        &summary_text,
    );

    let final_proposal = run.proposal.clone();
    let awaiting_approval_step_ids: Vec<String> = outcomes
        .iter()
        .filter(|o| o.reason == "requires_approval")
        .map(|o| o.step_id.clone())
        .collect();
    Ok(json!({
        "run": run,
        "proposal": final_proposal,
        "step_outcomes": outcomes,
        "verifications": verifications,
        "evidence": after.evidence,
        "coverage": after.coverage,
        "deduplicated": after.deduplicated,
        "approval_step_ids": approval_step_ids,
        "awaiting_approval_step_ids": awaiting_approval_step_ids,
    }))
}
