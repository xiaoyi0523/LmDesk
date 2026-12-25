//! 领域工具目录（路线 5.2）：每个工具声明 input/output schema、
//! side_effect、secret_policy、timeout、size limits、idempotency；
//! 每场景只暴露相关工具（5–12 个），复用底层服务而非 GUI IPC。
//! 目录只做声明与校验，执行仍走既有 ToolExecutor/服务层。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DomainTool {
    pub name: String,
    pub description: String,
    /// 适用场景（scene 与 ContextEnvelope.scene 对齐）。
    pub scenes: Vec<String>,
    pub input_schema: Value,
    pub output_schema: Value,
    /// none|read|write|destructive
    pub side_effect: String,
    /// no_secrets|secret_ref_only：秘密只以引用出现，永不进模型上下文。
    pub secret_policy: String,
    pub timeout_ms: u64,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    #[serde(default)]
    pub max_rows: usize,
    /// idempotent|check_first|not_idempotent
    pub idempotency: String,
    /// 目标解析/能力声明：asset_id|resource_id|scan_id|shell_id|container_id
    pub supports: Vec<String>,
    pub requires_approval: bool,
}

fn schema(required: &[&str], props: &[(&str, &str)]) -> Value {
    let mut properties = serde_json::Map::new();
    for (name, ty) in props {
        properties.insert(name.to_string(), json!({ "type": ty }));
    }
    json!({
        "type": "object",
        "required": required,
        "properties": properties,
        "additionalProperties": true,
    })
}

fn tool(
    name: &str,
    description: &str,
    scenes: &[&str],
    input: Value,
    side_effect: &str,
    timeout_ms: u64,
    idempotency: &str,
    supports: &[&str],
) -> DomainTool {
    DomainTool {
        name: name.to_string(),
        description: description.to_string(),
        scenes: scenes.iter().map(|s| s.to_string()).collect(),
        input_schema: input,
        output_schema: schema(&["status"], &[("status", "string"), ("summary", "string")]),
        side_effect: side_effect.to_string(),
        secret_policy: "secret_ref_only".to_string(),
        timeout_ms,
        max_input_bytes: 16 * 1024,
        max_output_bytes: 64 * 1024,
        max_rows: 200,
        idempotency: idempotency.to_string(),
        supports: supports.iter().map(|s| s.to_string()).collect(),
        requires_approval: matches!(side_effect, "write" | "destructive"),
    }
}

/// 全量目录（路线 5.2 建议接口）。新增工具先登记这里再接执行器。
pub fn tool_catalog() -> Vec<DomainTool> {
    vec![
        // 数据库
        tool("db_schema_summary", "表/列/索引结构摘要（不含业务行）",
            &["database", "sql", "incident"],
            schema(&["asset_id"], &[("asset_id", "string"), ("db", "string"), ("table", "string")]),
            "read", 15_000, "idempotent", &["asset_id"]),
        tool("db_explain_readonly", "普通 EXPLAIN 只读执行计划（ANALYZE 不在此工具内）",
            &["database", "sql"],
            schema(&["asset_id", "sql"], &[("asset_id", "string"), ("sql", "string")]),
            "read", 20_000, "idempotent", &["asset_id"]),
        tool("db_index_inventory", "已有索引清单，用于索引建议去重",
            &["database", "sql"],
            schema(&["asset_id"], &[("asset_id", "string"), ("table", "string")]),
            "read", 15_000, "idempotent", &["asset_id"]),
        tool("db_query_fingerprints", "慢查询指纹聚合（不回原始 SQL 全文）",
            &["database", "sql", "incident", "home"],
            schema(&["asset_id"], &[("asset_id", "string"), ("window_hours", "integer")]),
            "read", 15_000, "idempotent", &["asset_id"]),
        tool("db_schema_diff", "模型/结构差异预览，只出 diff 不落库",
            &["database"],
            schema(&["asset_id"], &[("asset_id", "string"), ("model_id", "string")]),
            "read", 20_000, "idempotent", &["asset_id"]),
        tool("db_query_builder_draft", "自然语言转查询构建器草稿，只填入不执行",
            &["database", "sql"],
            schema(&["asset_id", "intent"], &[("asset_id", "string"), ("intent", "string")]),
            "none", 5_000, "idempotent", &["asset_id"]),
        // 主机 / 容器
        tool("host_diagnostics", "主机 CPU/内存/磁盘/进程/端口诊断快照",
            &["host", "incident", "home", "terminal"],
            schema(&["asset_id"], &[("asset_id", "string")]),
            "read", 20_000, "idempotent", &["asset_id"]),
        tool("monitor_history_window", "监控历史窗口聚合（本地统计，模型只解释）",
            &["host", "incident", "home", "docker"],
            schema(&["asset_id", "from_ms", "to_ms"],
                &[("asset_id", "string"), ("from_ms", "integer"), ("to_ms", "integer")]),
            "read", 15_000, "idempotent", &["asset_id"]),
        tool("incident_evidence", "事故时间窗内多源证据聚合（feed/audit/health/task）",
            &["incident", "home", "host", "docker", "database"],
            schema(&[], &[("asset_id", "string"), ("window_hours", "integer")]),
            "read", 15_000, "idempotent", &["asset_id"]),
        tool("docker_inspect_summary", "容器 inspect 摘要（状态/退出码/健康/资源上限）",
            &["docker", "incident", "host"],
            schema(&["asset_id", "container_id"],
                &[("asset_id", "string"), ("container_id", "string")]),
            "read", 15_000, "idempotent", &["asset_id", "container_id"]),
        tool("docker_health_snapshot", "容器健康与日志尾部快照（限行数）",
            &["docker", "incident"],
            schema(&["asset_id", "container_id"],
                &[("asset_id", "string"), ("container_id", "string"), ("tail_lines", "integer")]),
            "read", 15_000, "idempotent", &["asset_id", "container_id"]),
        // 文件 / 磁盘 / 传输
        tool("disk_scan_summary", "已完成扫描的 TopN 占用摘要（复用 scan_id 不重扫）",
            &["disk", "incident", "host"],
            schema(&["scan_id"], &[("scan_id", "string"), ("top_n", "integer")]),
            "read", 10_000, "idempotent", &["scan_id"]),
        tool("disk_growth_diff", "两次扫描增量对比；缺基线时如实标注无增长结论",
            &["disk", "incident"],
            schema(&["scan_id"], &[("scan_id", "string"), ("baseline_scan_id", "string")]),
            "read", 10_000, "idempotent", &["scan_id"]),
        tool("transfer_plan_preview", "传输/同步计划预览（冲突与 ETA 本地计算）",
            &["transfer", "file"],
            schema(&["asset_id"], &[("asset_id", "string"), ("path", "string")]),
            "read", 20_000, "idempotent", &["asset_id"]),
        tool("file_diff_preview", "文件差异预览（脱敏、限字节）",
            &["file", "transfer", "terminal"],
            schema(&["path"], &[("path", "string"), ("asset_id", "string")]),
            "read", 10_000, "idempotent", &["asset_id"]),
        // 调度 / 自动化
        tool("schedule_action_catalog", "自动化动作注册表目录（可编排动作与参数）",
            &["automation", "incident"],
            schema(&[], &[("scene", "string")]),
            "none", 5_000, "idempotent", &[]),
        tool("automation_dry_run", "自动化 DAG 预演校验，不落授权不执行",
            &["automation"],
            schema(&["dag"], &[("dag", "object")]),
            "none", 10_000, "idempotent", &[]),
        tool("task_run_evidence", "任务运行证据（run/step/目标/实际结果）",
            &["automation", "incident", "home"],
            schema(&["run_id"], &[("run_id", "string")]),
            "read", 10_000, "idempotent", &["resource_id"]),
        tool("worker_capabilities", "独立 Worker 实际执行器支持矩阵",
            &["automation"],
            schema(&[], &[]),
            "none", 5_000, "idempotent", &[]),
        tool("verification_check", "执行后验证检查（指标/健康/文件存在等）",
            &["automation", "incident", "docker", "host", "database", "disk"],
            schema(&["kind", "expected"], &[("kind", "string"), ("expected", "string"),
                ("asset_id", "string"), ("resource_id", "string")]),
            "read", 30_000, "check_first", &["asset_id", "resource_id"]),
        // 终端
        tool("terminal_context_summary", "终端会话上下文摘要（shell/cwd/最近退出码，限日志）",
            &["terminal", "host"],
            schema(&["shell_id"], &[("shell_id", "string"), ("tail_lines", "integer")]),
            "read", 5_000, "idempotent", &["shell_id"]),
    ]
}

pub fn find_tool(name: &str) -> Option<DomainTool> {
    tool_catalog().into_iter().find(|t| t.name == name)
}

/// 每场景只暴露相关工具，上限 12（路线 5.2 初始目标 5–12）。
pub fn tools_for_scene(scene: &str) -> Vec<DomainTool> {
    let mut list: Vec<DomainTool> = tool_catalog()
        .into_iter()
        .filter(|t| t.scenes.iter().any(|s| s == scene))
        .collect();
    list.truncate(12);
    list
}

pub fn known_scenes() -> Vec<String> {
    let mut scenes: Vec<String> = Vec::new();
    for t in tool_catalog() {
        for s in t.scenes {
            if !scenes.contains(&s) {
                scenes.push(s);
            }
        }
    }
    scenes.sort();
    scenes
}

/// 调用前校验：工具存在、场景暴露、参数大小、必填字段、写权限。
/// 返回工具声明供执行层按 timeout/limits 执行。
pub fn validate_tool_call(
    scene: &str,
    name: &str,
    params: &Value,
    allow_write: bool,
) -> Result<DomainTool, String> {
    let tool = find_tool(name).ok_or_else(|| format!("未知领域工具：{name}"))?;
    if !tool.scenes.iter().any(|s| s == scene) {
        return Err(format!("工具 {name} 不在场景 {scene} 暴露范围内"));
    }
    let size = params.to_string().len();
    if size > tool.max_input_bytes {
        return Err(format!(
            "工具 {name} 参数 {size} 字节超上限 {}",
            tool.max_input_bytes
        ));
    }
    if let Some(required) = tool.input_schema["required"].as_array() {
        for field in required.iter().filter_map(|v| v.as_str()) {
            let present = params
                .get(field)
                .is_some_and(|v| !v.is_null() && v.as_str().map_or(true, |s| !s.trim().is_empty()));
            if !present {
                return Err(format!("工具 {name} 缺少必填参数 {field}"));
            }
        }
    }
    if matches!(tool.side_effect.as_str(), "write" | "destructive") && !allow_write {
        return Err(format!("工具 {name} 为写操作，当前 consent 不允许写入"));
    }
    Ok(tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_declarations_complete() {
        let catalog = tool_catalog();
        assert!(catalog.len() >= 19);
        for t in &catalog {
            assert!(!t.scenes.is_empty(), "{}", t.name);
            assert!(t.timeout_ms > 0, "{}", t.name);
            assert!(t.max_input_bytes > 0 && t.max_output_bytes > 0, "{}", t.name);
            assert!(matches!(
                t.idempotency.as_str(),
                "idempotent" | "check_first" | "not_idempotent"
            ));
            assert!(t.input_schema.get("type").is_some());
            assert!(t.output_schema.get("type").is_some());
        }
        // 名称不重复
        let mut names: Vec<&str> = catalog.iter().map(|t| t.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), catalog.len());
    }

    #[test]
    fn scene_exposure_is_scoped() {
        for scene in known_scenes() {
            let tools = tools_for_scene(&scene);
            assert!(!tools.is_empty(), "{scene}");
            assert!(tools.len() <= 12, "{scene}: {}", tools.len());
            assert!(tools.iter().all(|t| t.scenes.contains(&scene)));
        }
        // SQL 场景不暴露磁盘工具
        assert!(tools_for_scene("sql").iter().all(|t| t.name != "disk_scan_summary"));
        assert!(tools_for_scene("nope").is_empty());
    }

    #[test]
    fn validate_call_checks() {
        assert!(validate_tool_call("sql", "db_explain_readonly",
            &json!({"asset_id": "a1", "sql": "select 1"}), false).is_ok());
        // 缺必填
        assert!(validate_tool_call("sql", "db_explain_readonly",
            &json!({"asset_id": "a1"}), false).is_err());
        // 场景不暴露
        assert!(validate_tool_call("sql", "disk_scan_summary",
            &json!({"scan_id": "s1"}), false).is_err());
        // 未知工具
        assert!(validate_tool_call("sql", "rm_rf", &json!({}), true).is_err());
        // 参数超限
        let big = json!({"asset_id": "a1", "sql": "x".repeat(20_000)});
        assert!(validate_tool_call("sql", "db_explain_readonly", &big, false).is_err());
    }
}
