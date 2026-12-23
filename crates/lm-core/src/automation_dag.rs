//! 自动化 DAG 规格：节点/条件边、校验（环/孤儿/汇合/并行层）、
//! 拓扑分层、旧 steps 线性规格与 DAG 互转（roundtrip）、运行图状态推进
//! 与失败回滚计划。纯逻辑，不执行任何动作。
use crate::automation_registry::validate_step;
use crate::schedule_logic::is_write_step;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "expr")]
pub enum EdgeCondition {
    /// 前驱成功才走（旧 steps condition=success）
    OnSuccess,
    /// 前驱失败才走（condition=failure）
    OnFailure,
    /// 无论成败都走（condition=always）
    Always,
    /// 表达式条件（由执行层用变量求值，本模块只存不算）
    Expr(String),
}
impl Default for EdgeCondition {
    fn default() -> Self {
        Self::OnSuccess
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DagNode {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub action: String,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub timeout_secs: u64,
    /// 执行前需人工审批（运行图里先进入 awaiting_approval）
    #[serde(default)]
    pub approval: bool,
    /// 本节点成功后若后续失败，用该节点 id 指向的节点回滚
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<String>,
    /// 原始旧 step 全量保留，保证 steps->DAG->steps 无损 roundtrip
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub step: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DagEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub condition: EdgeCondition,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DagSpec {
    pub nodes: Vec<DagNode>,
    #[serde(default)]
    pub edges: Vec<DagEdge>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DagValidation {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// 拓扑分层（同层可并行）；有环时为空
    pub layers: Vec<Vec<String>>,
    /// 入度 >=2 的汇合节点
    pub joins: Vec<String>,
    /// 孤儿节点（多节点图中与任何边/回滚引用都无关）
    pub orphans: Vec<String>,
}
impl DagValidation {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
    /// 含并行节点的层（层宽 >1）
    pub fn parallel_layers(&self) -> Vec<Vec<String>> {
        self.layers.iter().filter(|l| l.len() > 1).cloned().collect()
    }
}

impl DagSpec {
    pub fn node(&self, id: &str) -> Option<&DagNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
    fn preds(&self, id: &str) -> Vec<&DagEdge> {
        self.edges.iter().filter(|e| e.to == id).collect()
    }
    fn succs(&self, id: &str) -> Vec<&DagEdge> {
        self.edges.iter().filter(|e| e.from == id).collect()
    }

    /// 全量校验：重复 id、未知引用、自环、环、孤儿、审批进并行层、
    /// 回滚引用有效性、每节点按注册表校验动作参数。
    pub fn validate(&self) -> DagValidation {
        let mut v = DagValidation::default();
        if self.nodes.is_empty() {
            v.errors.push("DAG 至少需要一个节点".into());
            return v;
        }
        let mut ids = HashSet::new();
        for n in &self.nodes {
            if n.id.trim().is_empty() {
                v.errors.push("节点 id 不能为空".into());
            } else if !ids.insert(n.id.clone()) {
                v.errors.push(format!("节点 id 重复：{}", n.id));
            }
            let step = json!({"action": n.action, "config": n.config});
            for e in validate_step(&step, None) {
                v.errors.push(format!("节点「{}」：{e}", n.id));
            }
            if let Some(rb) = &n.rollback {
                if rb == &n.id {
                    v.errors.push(format!("节点「{}」回滚不能指向自己", n.id));
                } else if self.node(rb).is_none() {
                    v.errors.push(format!("节点「{}」回滚节点不存在：{rb}", n.id));
                }
            }
        }
        let mut edge_keys = HashSet::new();
        for e in &self.edges {
            if e.from == e.to {
                v.errors.push(format!("自环边：{} -> {}", e.from, e.to));
            }
            for end in [&e.from, &e.to] {
                if !ids.contains(end) {
                    v.errors.push(format!("边引用未知节点：{end}"));
                }
            }
            if !edge_keys.insert((e.from.clone(), e.to.clone())) {
                v.warnings.push(format!("重复边：{} -> {}", e.from, e.to));
            }
        }
        // 汇合与孤儿
        let rollback_refs: HashSet<&str> = self
            .nodes
            .iter()
            .filter_map(|n| n.rollback.as_deref())
            .collect();
        for n in &self.nodes {
            if self.preds(&n.id).len() >= 2 {
                v.joins.push(n.id.clone());
            }
            let connected = !self.preds(&n.id).is_empty()
                || !self.succs(&n.id).is_empty()
                || rollback_refs.contains(n.id.as_str())
                || n.rollback.is_some();
            if self.nodes.len() > 1 && !connected {
                v.orphans.push(n.id.clone());
                v.errors.push(format!(
                    "孤儿节点「{}」：与任何边/回滚引用都无关，多半漏连",
                    n.id
                ));
            }
        }
        // 环检测 + 分层（Kahn 最长路径层）
        match self.topo_layers() {
            Ok(layers) => {
                // 审批是屏障：与同层其它节点并行会绕过审批语义
                for layer in &layers {
                    if layer.len() > 1 {
                        for id in layer {
                            if self.node(id).map(|n| n.approval).unwrap_or(false) {
                                v.errors.push(format!(
                                    "审批节点「{id}」位于并行层，审批须单独成层"
                                ));
                            }
                        }
                    }
                }
                v.layers = layers;
            }
            Err(cycle) => {
                v.errors.push(format!("DAG 存在环：{}", cycle.join(" -> ")));
            }
        }
        v
    }

    /// 拓扑分层：layer = 1 + max(前驱 layer)，同层无依赖可并行。
    /// 有环时 Err 给出环上节点序列。
    pub fn topo_layers(&self) -> Result<Vec<Vec<String>>, Vec<String>> {
        let ids: Vec<&str> = self.nodes.iter().map(|n| n.id.as_str()).collect();
        let known: HashSet<&str> = ids.iter().copied().collect();
        let mut indeg: HashMap<&str, usize> = ids.iter().map(|i| (*i, 0)).collect();
        for e in &self.edges {
            if known.contains(e.from.as_str()) && known.contains(e.to.as_str()) && e.from != e.to {
                *indeg.get_mut(e.to.as_str()).unwrap() += 1;
            }
        }
        let mut layer_of: HashMap<&str, usize> = HashMap::new();
        let mut queue: Vec<&str> = ids.iter().copied().filter(|i| indeg[i] == 0).collect();
        let mut done = 0usize;
        while let Some(id) = queue.first().copied() {
            queue.remove(0);
            done += 1;
            let my_layer = layer_of.get(id).copied().unwrap_or(0);
            for e in self.succs(id) {
                if !known.contains(e.to.as_str()) {
                    continue;
                }
                let entry = layer_of.entry(e.to.as_str()).or_insert(0);
                *entry = (*entry).max(my_layer + 1);
                let d = indeg.get_mut(e.to.as_str()).unwrap();
                *d -= 1;
                if *d == 0 {
                    queue.push(e.to.as_str());
                }
            }
        }
        if done < ids.len() {
            // 未处理完的节点都在环上或环下游；DFS 精确找环
            return Err(self.find_cycle().unwrap_or_else(|| {
                ids.iter()
                    .filter(|i| indeg[**i] > 0)
                    .map(|s| s.to_string())
                    .collect()
            }));
        }
        let max_layer = layer_of.values().copied().max().unwrap_or(0);
        let mut layers = vec![Vec::new(); max_layer + 1];
        for id in &ids {
            layers[layer_of.get(id).copied().unwrap_or(0)].push(id.to_string());
        }
        Ok(layers)
    }

    fn find_cycle(&self) -> Option<Vec<String>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Visiting,
            Done,
        }
        fn dfs<'a>(
            spec: &'a DagSpec,
            id: &'a str,
            marks: &mut HashMap<&'a str, Mark>,
            stack: &mut Vec<&'a str>,
        ) -> Option<Vec<String>> {
            marks.insert(id, Mark::Visiting);
            stack.push(id);
            for e in spec.succs(id) {
                let to = e.to.as_str();
                if spec.node(to).is_none() {
                    continue;
                }
                match marks.get(to) {
                    Some(Mark::Visiting) => {
                        let start = stack.iter().position(|x| *x == to).unwrap_or(0);
                        let mut cycle: Vec<String> =
                            stack[start..].iter().map(|s| s.to_string()).collect();
                        cycle.push(to.to_string());
                        return Some(cycle);
                    }
                    Some(Mark::Done) => {}
                    None => {
                        if let Some(c) = dfs(spec, to, marks, stack) {
                            return Some(c);
                        }
                    }
                }
            }
            stack.pop();
            marks.insert(id, Mark::Done);
            None
        }
        let mut marks = HashMap::new();
        let mut stack = Vec::new();
        for n in &self.nodes {
            if !marks.contains_key(n.id.as_str()) {
                if let Some(c) = dfs(self, &n.id, &mut marks, &mut stack) {
                    return Some(c);
                }
            }
        }
        None
    }
}

/// 旧 steps 线性规格 -> DAG：相邻步连边，condition 映射边条件；
/// 同 parallel_group 的步同层（共享前驱、共同指向下一步）。
pub fn steps_to_dag(steps: &[Value]) -> DagSpec {
    let mut nodes = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let id = s
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|x| !x.trim().is_empty())
            .map(|x| x.to_string())
            .unwrap_or_else(|| format!("s{}", i + 1));
        nodes.push(DagNode {
            name: s.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
            action: s.get("action").and_then(|v| v.as_str()).unwrap_or("").into(),
            config: s.get("config").cloned().unwrap_or_else(|| json!({})),
            timeout_secs: s.get("timeout_secs").and_then(|v| v.as_u64()).unwrap_or(0),
            approval: s.get("action").and_then(|v| v.as_str()) == Some("approval"),
            rollback: s
                .get("rollback_step_id")
                .and_then(|v| v.as_str())
                .filter(|x| !x.trim().is_empty())
                .map(|x| x.to_string()),
            step: s.clone(),
            id,
        });
    }
    // 按 parallel_group 分组：连续同组为一层，层间全连接
    let group_of = |i: usize| -> String {
        steps[i]
            .get("parallel_group")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mut layers: Vec<Vec<usize>> = Vec::new();
    for i in 0..steps.len() {
        let g = group_of(i);
        let join_prev = !g.is_empty()
            && i > 0
            && group_of(i - 1) == g
            && layers.last().map(|l: &Vec<usize>| l.contains(&(i - 1))).unwrap_or(false);
        if join_prev {
            layers.last_mut().unwrap().push(i);
        } else {
            layers.push(vec![i]);
        }
    }
    let cond_of = |i: usize| match steps[i].get("condition").and_then(|v| v.as_str()) {
        Some("failure") => EdgeCondition::OnFailure,
        Some("always") => EdgeCondition::Always,
        _ => EdgeCondition::OnSuccess,
    };
    let mut edges = Vec::new();
    for w in layers.windows(2) {
        for &from in &w[0] {
            for &to in &w[1] {
                edges.push(DagEdge {
                    from: nodes[from].id.clone(),
                    to: nodes[to].id.clone(),
                    // 边条件取目标步的 condition（旧语义：本步何时执行）
                    condition: cond_of(to),
                });
            }
        }
    }
    DagSpec { nodes, edges }
}

/// DAG -> 旧 steps：拓扑序输出；有原始 step 的节点原样还原（无损），
/// 新建节点合成 step，parallel_group 按并行层标注，condition 取入边条件。
pub fn dag_to_steps(spec: &DagSpec) -> Result<Vec<Value>, String> {
    let layers = spec
        .topo_layers()
        .map_err(|cycle| format!("DAG 存在环，无法转回 steps：{}", cycle.join(" -> ")))?;
    let mut out = Vec::new();
    for (layer_idx, layer) in layers.iter().enumerate() {
        for id in layer {
            let node = spec.node(id).ok_or_else(|| format!("节点不存在：{id}"))?;
            if !node.step.is_null() {
                out.push(node.step.clone());
                continue;
            }
            let condition = spec
                .preds(id)
                .first()
                .map(|e| match &e.condition {
                    EdgeCondition::OnFailure => "failure",
                    EdgeCondition::Always => "always",
                    _ => "success",
                })
                .unwrap_or("success");
            let mut step = json!({
                "id": node.id,
                "name": if node.name.is_empty() { node.id.clone() } else { node.name.clone() },
                "action": node.action,
                "config": node.config,
                "condition": condition,
                "timeout_secs": node.timeout_secs,
            });
            if layer.len() > 1 {
                step["parallel_group"] = json!(format!("layer-{layer_idx}"));
            }
            if let Some(rb) = &node.rollback {
                step["rollback_step_id"] = json!(rb);
            }
            out.push(step);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Pending,
    Running,
    Ok,
    Failed,
    Skipped,
    AwaitingApproval,
}
impl NodeState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Ok | Self::Failed | Self::Skipped)
    }
}

/// 运行图状态推进。执行层负责真正跑动作，本结构只管状态机：
/// 前驱满足边条件才 ready；审批节点先 awaiting_approval，人工批准后
/// 才可 start；失败使 OnSuccess 下游 skipped、OnFailure/Always 下游 ready。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DagRun {
    pub states: BTreeMap<String, NodeState>,
    /// 人工已批准的审批节点
    #[serde(default)]
    pub approved: BTreeSet<String>,
}

fn is_rollback_target(spec: &DagSpec, id: &str) -> bool {
    spec.nodes.iter().any(|n| n.rollback.as_deref() == Some(id))
}

impl DagRun {
    pub fn new(spec: &DagSpec) -> Self {
        Self {
            states: spec.nodes.iter().map(|n| (n.id.clone(), NodeState::Pending)).collect(),
            approved: BTreeSet::new(),
        }
    }

    fn edge_satisfied(&self, e: &DagEdge) -> Option<bool> {
        // None = 前驱未终态，还不能判定
        match self.states.get(&e.from).copied().unwrap_or(NodeState::Pending) {
            NodeState::Ok => Some(matches!(
                e.condition,
                EdgeCondition::OnSuccess | EdgeCondition::Always | EdgeCondition::Expr(_)
            )),
            NodeState::Failed => Some(matches!(
                e.condition,
                EdgeCondition::OnFailure | EdgeCondition::Always
            )),
            NodeState::Skipped => Some(matches!(e.condition, EdgeCondition::Always)),
            _ => None,
        }
    }

    /// 推进一轮：把前驱已判定且不满足的 pending 节点标 skipped，
    /// 审批节点前驱满足时标 awaiting_approval。返回本轮变更的节点。
    pub fn advance(&mut self, spec: &DagSpec) -> Vec<String> {
        let mut changed = Vec::new();
        loop {
            let mut progressed = false;
            for node in &spec.nodes {
                if is_rollback_target(spec, &node.id) {
                    continue; // 回滚节点不进主流程，只在失败回滚计划里出现
                }
                if self.states.get(&node.id) != Some(&NodeState::Pending) {
                    continue;
                }
                let preds = spec.preds(&node.id);
                if preds.is_empty() {
                    if node.approval && !self.approved.contains(&node.id) {
                        self.states.insert(node.id.clone(), NodeState::AwaitingApproval);
                        changed.push(node.id.clone());
                        progressed = true;
                    }
                    continue;
                }
                let verdicts: Vec<Option<bool>> =
                    preds.iter().map(|e| self.edge_satisfied(e)).collect();
                if verdicts.iter().any(|v| v.is_none()) {
                    continue; // 还有前驱没跑完
                }
                if verdicts.iter().all(|v| *v == Some(false)) {
                    self.states.insert(node.id.clone(), NodeState::Skipped);
                    changed.push(node.id.clone());
                    progressed = true;
                } else if node.approval && !self.approved.contains(&node.id) {
                    self.states.insert(node.id.clone(), NodeState::AwaitingApproval);
                    changed.push(node.id.clone());
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        changed
    }

    /// 当前可启动的节点（pending 且前驱条件满足；审批节点须已批准）。
    pub fn ready_nodes(&self, spec: &DagSpec) -> Vec<String> {
        spec.nodes
            .iter()
            .filter(|node| {
                if is_rollback_target(spec, &node.id) {
                    return false;
                }
                if self.states.get(&node.id) != Some(&NodeState::Pending) {
                    return false;
                }
                if node.approval && !self.approved.contains(&node.id) {
                    return false;
                }
                let preds = spec.preds(&node.id);
                if preds.is_empty() {
                    return true;
                }
                let verdicts: Vec<Option<bool>> =
                    preds.iter().map(|e| self.edge_satisfied(e)).collect();
                verdicts.iter().all(|v| v.is_some())
                    && verdicts.iter().any(|v| *v == Some(true))
            })
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn approve(&mut self, node_id: &str) -> Result<(), String> {
        match self.states.get(node_id) {
            Some(NodeState::AwaitingApproval) => {
                self.approved.insert(node_id.to_string());
                self.states.insert(node_id.to_string(), NodeState::Pending);
                Ok(())
            }
            Some(s) => Err(format!("节点 {node_id} 当前状态 {s:?}，不在等待审批")),
            None => Err(format!("节点不存在：{node_id}")),
        }
    }

    pub fn start(&mut self, spec: &DagSpec, node_id: &str) -> Result<(), String> {
        if !self.ready_nodes(spec).iter().any(|id| id == node_id) {
            return Err(format!("节点 {node_id} 尚未就绪（前驱未满足或未审批）"));
        }
        self.states.insert(node_id.to_string(), NodeState::Running);
        Ok(())
    }

    pub fn finish(&mut self, spec: &DagSpec, node_id: &str, ok: bool) -> Result<Vec<String>, String> {
        if self.states.get(node_id) != Some(&NodeState::Running) {
            return Err(format!("节点 {node_id} 不在运行中，不能落终态"));
        }
        self.states.insert(
            node_id.to_string(),
            if ok { NodeState::Ok } else { NodeState::Failed },
        );
        Ok(self.advance(spec))
    }

    /// 主流程是否结束（回滚节点不计入，它只在回滚计划里执行）。
    pub fn is_done(&self, spec: &DagSpec) -> bool {
        spec.nodes
            .iter()
            .filter(|n| !is_rollback_target(spec, &n.id))
            .all(|n| self.states.get(&n.id).map(|s| s.is_terminal()).unwrap_or(false))
    }
    pub fn any_failed(&self) -> bool {
        self.states.values().any(|s| *s == NodeState::Failed)
    }

    /// 失败回滚计划：已成功且配了 rollback 的写节点，按拓扑逆序
    /// 给出要执行的回滚节点。只读节点不回滚；未成功的节点不回滚。
    pub fn rollback_plan(&self, spec: &DagSpec) -> Vec<String> {
        if !self.any_failed() {
            return Vec::new();
        }
        let layers = spec.topo_layers().unwrap_or_default();
        let mut plan = Vec::new();
        for layer in layers.iter().rev() {
            for id in layer.iter().rev() {
                let Some(node) = spec.node(id) else { continue };
                if self.states.get(id) != Some(&NodeState::Ok) {
                    continue;
                }
                let step = json!({"action": node.action, "config": node.config});
                if !is_write_step(&step) {
                    continue;
                }
                if let Some(rb) = &node.rollback {
                    if !plan.contains(rb) {
                        plan.push(rb.clone());
                    }
                }
            }
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, action: &str) -> DagNode {
        DagNode {
            id: id.into(),
            name: id.into(),
            action: action.into(),
            config: json!({}),
            timeout_secs: 60,
            approval: false,
            rollback: None,
            step: Value::Null,
        }
    }
    fn edge(from: &str, to: &str) -> DagEdge {
        DagEdge { from: from.into(), to: to.into(), condition: EdgeCondition::OnSuccess }
    }

    #[test]
    fn validate_cycle_orphan_join_parallel() {
        let spec = DagSpec {
            nodes: vec![node("a", "health"), node("b", "health"), node("c", "health")],
            edges: vec![edge("a", "b"), edge("b", "a"), edge("a", "c"), edge("b", "c")],
        };
        let v = spec.validate();
        assert!(!v.ok());
        assert!(v.errors.iter().any(|e| e.contains("环")), "{:?}", v.errors);
        assert_eq!(v.joins, vec!["c"]);

        let spec = DagSpec {
            nodes: vec![node("a", "health"), node("b", "health"), node("lonely", "health")],
            edges: vec![edge("a", "b")],
        };
        let v = spec.validate();
        assert_eq!(v.orphans, vec!["lonely"]);

        // 菱形：a -> {b,c} -> d，b/c 并行层
        let spec = DagSpec {
            nodes: vec![
                node("a", "health"), node("b", "health"),
                node("c", "health"), node("d", "health"),
            ],
            edges: vec![edge("a", "b"), edge("a", "c"), edge("b", "d"), edge("c", "d")],
        };
        let v = spec.validate();
        assert!(v.ok(), "{:?}", v.errors);
        assert_eq!(v.layers.len(), 3);
        assert_eq!(v.parallel_layers(), vec![vec!["b".to_string(), "c".to_string()]]);
        assert_eq!(v.joins, vec!["d"]);
    }

    #[test]
    fn steps_roundtrip_preserves_fields() {
        let steps = vec![
            json!({"id":"s1","name":"备份","action":"backup_db","config":{"dir":"/tmp/b","keep":7},
                   "condition":"success","timeout_secs":600,"retry_count":2}),
            json!({"id":"s2","name":"校验","action":"health","config":{},
                   "condition":"success","timeout_secs":60,"parallel_group":"g1"}),
            json!({"id":"s3","name":"巡检","action":"patrol","config":{},
                   "condition":"success","timeout_secs":60,"parallel_group":"g1"}),
            json!({"id":"s4","name":"告警","action":"notify","config":{"title":"失败"},
                   "condition":"failure","timeout_secs":30}),
        ];
        let dag = steps_to_dag(&steps);
        assert!(dag.validate().ok(), "{:?}", dag.validate().errors);
        // s2/s3 同层并行
        let layers = dag.topo_layers().unwrap();
        assert!(layers.iter().any(|l| l.len() == 2), "{layers:?}");
        let back = dag_to_steps(&dag).unwrap();
        assert_eq!(back, steps, "roundtrip 须无损");
    }

    #[test]
    fn run_state_failure_skip_and_rollback() {
        let mut write_node = node("w", "cleanup_files");
        write_node.config = json!({"path": "/tmp/x"});
        write_node.rollback = Some("rb".into());
        let spec = DagSpec {
            nodes: vec![
                write_node,
                node("rb", "notify"),
                node("boom", "health"),
                node("after_ok", "notify"),
                node("on_fail", "notify"),
            ],
            edges: vec![
                edge("w", "boom"),
                DagEdge { from: "boom".into(), to: "after_ok".into(), condition: EdgeCondition::OnSuccess },
                DagEdge { from: "boom".into(), to: "on_fail".into(), condition: EdgeCondition::OnFailure },
            ],
        };
        let mut run = DagRun::new(&spec);
        run.advance(&spec);
        assert_eq!(run.ready_nodes(&spec), vec!["w"]);
        run.start(&spec, "w").unwrap();
        run.finish(&spec, "w", true).unwrap();
        run.start(&spec, "boom").unwrap();
        run.finish(&spec, "boom", false).unwrap();
        assert_eq!(run.states["after_ok"], NodeState::Skipped);
        assert_eq!(run.ready_nodes(&spec), vec!["on_fail"]);
        assert_eq!(run.rollback_plan(&spec), vec!["rb"]);
    }

    #[test]
    fn approval_gate() {
        let mut gate = node("gate", "approval");
        gate.approval = true;
        let spec = DagSpec {
            nodes: vec![node("a", "health"), gate, node("b", "notify")],
            edges: vec![edge("a", "gate"), edge("gate", "b")],
        };
        let mut run = DagRun::new(&spec);
        run.advance(&spec);
        run.start(&spec, "a").unwrap();
        run.finish(&spec, "a", true).unwrap();
        assert_eq!(run.states["gate"], NodeState::AwaitingApproval);
        assert!(run.ready_nodes(&spec).is_empty());
        assert!(run.start(&spec, "gate").is_err());
        run.approve("gate").unwrap();
        assert_eq!(run.ready_nodes(&spec), vec!["gate"]);
    }

}
