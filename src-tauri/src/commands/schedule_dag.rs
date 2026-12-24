//! R01/R02：DAG IR 校验/调度纯函数与外部草稿预授权剥除。
//! 从 schedule_exec 拆出（单文件规范）；执行循环仍在 schedule_exec，
//! 本模块只放可单测的纯逻辑，语义与前端 api/schedule-dag.js 一致。
use super::{b, s};
use serde_json::Value;
use std::collections::HashMap as StdHashMap;

// ---------- R02 外部草稿预授权剥除（后端权威）----------
// 与前端 stripAuthorizationFields 同一份键表。外部草稿标记
// spec.external_draft=true 时，执行器在派发前对 spec 与 payload
// 递归剥除全部授权字段（含嵌套 loop 内层、rollback 对象、
// subtask 参数、spec/payload 顶层），不信任前端是否剥干净；
// 用户在编辑器审查确认启用后标记清除，自己勾选的预授权才生效。
pub(crate) const AUTHORIZATION_KEYS: [&str; 8] = [
    "preauthorized", "pre_authorized", "skip_approval",
    "approval_bypass", "bypass_approval", "authorized",
    "auto_execute", "autoExecute",
];
pub(crate) fn strip_authorization_fields(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for key in AUTHORIZATION_KEYS { map.remove(key); }
            for (key, child) in map.iter_mut() {
                // subtask 参数文本形态（k=v 每行一条）同样剥授权行
                if key == "params" {
                    if let Value::String(text) = child {
                        *text = text.lines().filter(|line| {
                            !AUTHORIZATION_KEYS.contains(
                                &line.split('=').next().unwrap_or("").trim())
                        }).collect::<Vec<_>>().join("\n");
                        continue;
                    }
                }
                strip_authorization_fields(child);
            }
        }
        Value::Array(arr) => {
            for child in arr { strip_authorization_fields(child); }
        }
        _ => {}
    }
}
pub(crate) fn is_external_draft(spec: &Value) -> bool {
    spec.get("external_draft").and_then(|v| v.as_bool()) == Some(true)
}

// ---------- R01 DAG IR（编辑器与执行器同一模型）----------
// spec.steps 是节点（id 不可变、target_asset_id 为节点实际目标、
// approval=true 为执行前屏障、join_policy all/any），spec.edges
// 是边 [{id,from,to,condition: success|failure|always}]。spec 含
// edges 数组即 DAG 模式，按就绪节点调度不按数组顺序；无 edges
// 的存量任务走线性旧语义。不支持的边条件/环/悬空边明确报错，
// 绝不无提示丢弃后按线性跑。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NodeState { Pending, Running, Success, Failure, Skipped }
impl NodeState {
    pub(crate) fn terminal(self) -> bool {
        matches!(self, NodeState::Success | NodeState::Failure
            | NodeState::Skipped)
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NodeState::Success => "success",
            NodeState::Failure => "failure",
            NodeState::Skipped => "skipped",
            _ => "pending",
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct DagEdge {
    pub id: String, pub from: usize, pub to: usize, pub condition: String,
}
#[derive(Clone, Debug)]
pub(crate) struct DagIr {
    pub edges: Vec<DagEdge>,
    pub incoming: Vec<Vec<usize>>, // 每节点入边下标
    pub join_any: Vec<bool>,
}
fn normalize_edge_condition(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "success" | "on_success" | "succeeded" => Some("success"),
        "failure" | "on_failure" | "failed" => Some("failure"),
        "always" => Some("always"),
        _ => None,
    }
}
/// 校验并解析 DAG IR。无 edges 返回 Ok(None)（线性模式）。
/// prune_missing 仅供内部「只重试失败目标」的派生 spec：步骤被
/// 裁剪后指向已移除步骤的边随之剪除（用户显式重试该步）；
/// 持久化任务的悬空边一律报错拒绝执行。
pub(crate) fn validate_dag_spec(spec: &Value, prune_missing: bool)
    -> Result<Option<DagIr>, String> {
    let Some(raw_edges) = spec.get("edges").and_then(|v| v.as_array())
        else { return Ok(None) };
    let steps = spec.get("steps").and_then(|v| v.as_array())
        .cloned().unwrap_or_default();
    let mut index_by_id: StdHashMap<String, usize> = StdHashMap::new();
    let mut join_any = Vec::with_capacity(steps.len());
    for (i, step) in steps.iter().enumerate() {
        let id = s(step, "id");
        if id.is_empty() {
            return Err(format!("DAG 节点缺少 id（第 {} 个步骤），拒绝执行", i + 1));
        }
        if index_by_id.insert(id.clone(), i).is_some() {
            return Err(format!("DAG 节点 id 重复：{id}，拒绝执行"));
        }
        let join = {
            let j = s(step, "join_policy");
            if j.is_empty() { s(step, "join") } else { j }
        };
        match join.as_str() {
            "" | "all" => join_any.push(false),
            "any" => join_any.push(true),
            other => return Err(format!(
                "DAG 节点 {id} 汇合策略不支持：{other}（只支持 all/any），拒绝执行")),
        }
    }
    let mut edges = Vec::new();
    let mut edge_ids = std::collections::HashSet::new();
    let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    let mut indeg = vec![0usize; steps.len()];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    for raw in raw_edges {
        let from_id = s(raw, "from");
        let to_id = s(raw, "to");
        let condition_raw = s(raw, "condition");
        let condition = normalize_edge_condition(&condition_raw)
            .ok_or_else(|| format!(
                "DAG 边 {from_id} → {to_id} 条件不可表达：{condition_raw}\
                 （只支持 success/failure/always），拒绝执行而非丢弃该边"))?;
        let (Some(&from), Some(&to)) =
            (index_by_id.get(&from_id), index_by_id.get(&to_id))
            else {
                if prune_missing { continue; }
                return Err(format!(
                    "DAG 边引用不存在的节点：{from_id} → {to_id}，拒绝执行"));
            };
        if from == to {
            return Err(format!("DAG 节点 {from_id} 不能指向自己，拒绝执行"));
        }
        let mut id = s(raw, "id");
        if id.is_empty() { id = format!("e:{from_id}->{to_id}:{condition}"); }
        if !edge_ids.insert(id.clone()) {
            return Err(format!("DAG 边 id 重复：{id}，拒绝执行"));
        }
        incoming[to].push(edges.len());
        indeg[to] += 1;
        adj[from].push(to);
        edges.push(DagEdge { id, from, to, condition: condition.into() });
    }
    // Kahn 拓扑验环
    let mut queue: Vec<usize> =
        (0..steps.len()).filter(|i| indeg[*i] == 0).collect();
    let mut seen = 0usize;
    while let Some(i) = queue.pop() {
        seen += 1;
        for &to in &adj[i] {
            indeg[to] -= 1;
            if indeg[to] == 0 { queue.push(to); }
        }
    }
    if seen < steps.len() {
        return Err("DAG 编排存在环，无法确定执行顺序，拒绝执行".into());
    }
    Ok(Some(DagIr { edges, incoming, join_any }))
}
/// 纯调度步：返回 (本轮就绪节点, 本轮应跳过节点) 下标。
/// 全部前驱终结后才判定汇合：join all 须全部入边谓词满足，
/// join any 任一满足即可；不满足则跳过（skipped 不是 failure，
/// 下游 failure 边不触发、always 边触发）。
pub(crate) fn dag_ready(ir: &DagIr, states: &[NodeState])
    -> (Vec<usize>, Vec<usize>) {
    let mut ready = Vec::new();
    let mut skipped = Vec::new();
    for (i, state) in states.iter().enumerate() {
        if *state != NodeState::Pending { continue; }
        let ins = &ir.incoming[i];
        if ins.is_empty() { ready.push(i); continue; }
        if !ins.iter().all(|&e| states[ir.edges[e].from].terminal()) {
            continue;
        }
        let satisfied: Vec<bool> = ins.iter().map(|&e| {
            let edge = &ir.edges[e];
            edge.condition == "always"
                || (edge.condition == "success"
                    && states[edge.from] == NodeState::Success)
                || (edge.condition == "failure"
                    && states[edge.from] == NodeState::Failure)
        }).collect();
        let ok = if ir.join_any[i] {
            satisfied.iter().any(|x| *x)
        } else {
            satisfied.iter().all(|x| *x)
        };
        if ok { ready.push(i); } else { skipped.push(i); }
    }
    (ready, skipped)
}
/// 节点是否需要审批屏障：显式审批节点或 approval=true 的普通节点。
pub(crate) fn step_needs_approval(step: &Value) -> bool {
    s(step, "action") == "approval" || b(step, "approval")
}
