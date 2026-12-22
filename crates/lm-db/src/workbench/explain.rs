//! DB13 可视化执行计划：估算计划绝不运行原写入语句；实际执行
//! （ANALYZE）只允许只读语句。计划解析成节点树（扫描方式/估算行数/
//! 代价/索引/实际行数），支持前后对比。

use super::*;

/// 计划节点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlanNode {
    /// 节点标签（如 Seq Scan / Index Scan / table scan）。
    pub label: String,
    /// 扫描方式归类：seq_scan / index_scan / index_only / join / aggregate / sort / other。
    pub scan_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_rows: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// 实际执行行数（仅 ANALYZE）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_rows: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_time_ms: Option<f64>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub children: Vec<PlanNode>,
}

/// 计划结果：估算/实际严格区分。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExplainResult {
    /// estimate（未运行原语句）/ actual（已实际执行只读语句）。
    pub mode: String,
    pub sql: String,
    pub roots: Vec<PlanNode>,
    /// 原始计划文本/JSON（排查证据）。
    pub raw: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn strip_explain_prefix(sql: &str) -> &str {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("explain") {
        // 去掉 EXPLAIN 及可选的 (选项)/ANALYZE/FORMAT=JSON 前缀
        let mut rest = trimmed[7..].trim_start();
        if rest.starts_with('(') {
            if let Some(end) = rest.find(')') {
                rest = rest[end + 1..].trim_start();
            }
        }
        for kw in ["analyze ", "analyse ", "format=json ", "format = json "] {
            if rest.to_ascii_lowercase().starts_with(kw) {
                rest = rest[kw.len()..].trim_start();
            }
        }
        rest
    } else {
        trimmed
    }
}

/// 生成执行计划 SQL。analyze=true 时只允许只读语句（SELECT/WITH…SELECT），
/// 写入语句直接拒绝——查看计划不能顺带把数据改了。
pub fn explain_sql(kind: &str, sql: &str, analyze: bool) -> Result<String> {
    let canonical = workbench_kind(kind)?;
    let inner = strip_explain_prefix(sql);
    if inner.is_empty() {
        return Err(DbError::Query("SQL 为空，无法生成执行计划".into()));
    }
    if split_sql_statements(inner).len() > 1 {
        return Err(DbError::Query("执行计划一次只支持一条语句".into()));
    }
    let read_only = crate::is_read_query(inner) && !crate::is_write_statement(inner);
    if analyze && !read_only {
        return Err(DbError::Query(
            "实际执行计划（ANALYZE）只允许只读语句，写入语句请用估算计划".into(),
        ));
    }
    Ok(match (canonical, analyze) {
        ("mysql", false) => format!("EXPLAIN FORMAT=JSON {inner}"),
        ("mysql", true) => format!("EXPLAIN ANALYZE {inner}"),
        // Doris/StarRocks FE 的 EXPLAIN 是文本计划（无 FORMAT=JSON）
        ("doris" | "starrocks", false) => format!("EXPLAIN {inner}"),
        ("doris" | "starrocks", true) => format!("EXPLAIN ANALYZE {inner}"),
        ("postgres" | "duckdb", false) => {
            format!("EXPLAIN (FORMAT JSON) {inner}")
        }
        ("postgres" | "duckdb", true) => {
            format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {inner}")
        }
        ("sqlite", false) => format!("EXPLAIN QUERY PLAN {inner}"),
        ("sqlite", true) => {
            // SQLite 无 ANALYZE 计划：估算计划 + 实际行数由查询本身
            // 的结果计数补充，计划部分仍是 EXPLAIN QUERY PLAN。
            format!("EXPLAIN QUERY PLAN {inner}")
        }
        ("sql_server", _) => {
            // SHOWPLAN_XML 是会话设置：三段同会话顺序执行，中间
            // 一段返回计划 XML（估算，不运行原语句）。
            format!("SET SHOWPLAN_XML ON;\n{inner};\nSET SHOWPLAN_XML OFF")
        }
        ("clickhouse", false) => format!("EXPLAIN PLAN {inner}"),
        ("clickhouse", true) => format!("EXPLAIN PIPELINE {inner}"),
        ("tdengine", _) => format!("EXPLAIN {inner}"),
        ("cassandra", _) => {
            // CQL tracing：驱动会话拦截 TRACING 指令并回读 trace
            format!("TRACING ON;\n{inner};\nTRACING OFF")
        }
        ("mongo", _) => {
            let text = inner.trim();
            if text.contains(".explain(") {
                text.to_string()
            } else if text.starts_with("db.") {
                format!("{text}.explain(\"executionStats\")")
            } else {
                return Err(DbError::Query(
                    "Mongo 执行计划需要 db.<集合>.find(...)/aggregate(...) 形式".into(),
                ));
            }
        }
        ("elasticsearch", _) => {
            let text = inner.trim();
            if text.starts_with('{') {
                // DSL：profile API 返回分片级执行剖析
                let mut body: Value = serde_json::from_str(text)
                    .map_err(|e| DbError::Query(format!("DSL JSON 解析失败: {e}")))?;
                if let Value::Object(map) = &mut body {
                    map.insert("profile".into(), Value::Bool(true));
                }
                format!("POST /_search\n{}", serde_json::to_string(&body).unwrap_or_default())
            } else {
                // SQL：_sql/translate 给出等价 DSL 计划
                format!(
                    "POST /_sql/translate\n{}",
                    serde_json::json!({ "query": text }).to_string()
                )
            }
        }
        ("redis", _) => {
            // Redis 无查询计划：命令统计 + 慢日志 + 内存为等价分析
            "INFO commandstats\nSLOWLOG GET 20\nMEMORY STATS".to_string()
        }
        (other, _) => {
            return Err(DbError::Unsupported(format!(
                "{} 不支持可视化执行计划",
                display_kind(other)
            )))
        }
    })
}

fn scan_type_of(label: &str) -> &'static str {
    let lower = label.to_ascii_lowercase();
    if lower.contains("index only") {
        "index_only"
    } else if lower.contains("index") && (lower.contains("scan") || lower.contains("lookup") || lower.contains("search")) {
        "index_scan"
    } else if lower.contains("seq scan") || lower.contains("table scan") || label.contains("全表扫描") || lower.contains("full scan") || lower == "scan" {
        "seq_scan"
    } else if lower.contains("join") {
        "join"
    } else if lower.contains("aggregate") || lower.contains("group") {
        "aggregate"
    } else if lower.contains("sort") {
        "sort"
    } else {
        "other"
    }
}

fn pg_node(value: &Value) -> PlanNode {
    let get = |k: &str| value.get(k);
    let label = get("Node Type")
        .and_then(|v| v.as_str())
        .unwrap_or("节点")
        .to_string();
    let mut detail_parts = Vec::new();
    for key in ["Filter", "Index Cond", "Hash Cond", "Join Filter", "Sort Key", "Group Key"] {
        if let Some(v) = get(key) {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Array(items) => items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
                    .join(", "),
                other => other.to_string(),
            };
            if !text.is_empty() {
                detail_parts.push(format!("{key}: {text}"));
            }
        }
    }
    PlanNode {
        scan_type: scan_type_of(&label).to_string(),
        label,
        table: get("Relation Name").and_then(|v| v.as_str().map(str::to_string)),
        index: get("Index Name").and_then(|v| v.as_str().map(str::to_string)),
        estimated_rows: get("Plan Rows").and_then(|v| v.as_f64()),
        cost: get("Total Cost").and_then(|v| v.as_f64()),
        actual_rows: get("Actual Rows").and_then(|v| v.as_f64()),
        actual_time_ms: get("Actual Total Time").and_then(|v| v.as_f64()),
        detail: detail_parts.join("；"),
        children: get("Plans")
            .and_then(|v| v.as_array())
            .map(|items| items.iter().map(pg_node).collect())
            .unwrap_or_default(),
    }
}

fn mysql_node(value: &Value) -> Vec<PlanNode> {
    // MySQL FORMAT=JSON: {query_block: {table: {...}, nested_loop: [...], ...}}
    let mut nodes = Vec::new();
    fn walk(value: &Value, nodes: &mut Vec<PlanNode>) {
        match value {
            Value::Object(map) => {
                if let Some(table) = map.get("table") {
                    let access = table
                        .get("access_type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let label = match access {
                        "ALL" => "全表扫描 (ALL)".to_string(),
                        "index" => "索引扫描 (index)".to_string(),
                        "range" => "索引范围扫描 (range)".to_string(),
                        "ref" | "eq_ref" | "const" | "system" => {
                            format!("索引查找 ({access})")
                        }
                        other => format!("表访问 ({other})"),
                    };
                    let mut detail = Vec::new();
                    if let Some(cond) = table.get("attached_condition").and_then(|v| v.as_str()) {
                        detail.push(format!("条件: {cond}"));
                    }
                    if let Some(keys) = table.get("possible_keys").and_then(|v| v.as_array()) {
                        let names: Vec<&str> =
                            keys.iter().filter_map(|k| k.as_str()).collect();
                        if !names.is_empty() {
                            detail.push(format!("可用索引: {}", names.join(", ")));
                        }
                    }
                    nodes.push(PlanNode {
                        scan_type: match access {
                            "ALL" => "seq_scan".into(),
                            "index" => "index_scan".into(),
                            _ => "index_scan".into(),
                        },
                        label,
                        table: table
                            .get("table_name")
                            .and_then(|v| v.as_str().map(str::to_string)),
                        index: table
                            .get("key")
                            .and_then(|v| v.as_str().map(str::to_string)),
                        estimated_rows: table
                            .get("rows_examined_per_scan")
                            .and_then(|v| v.as_f64()),
                        cost: table
                            .get("cost_info")
                            .and_then(|c| c.get("read_cost"))
                            .and_then(|v| v.as_str())
                            .and_then(|s| s.parse::<f64>().ok()),
                        actual_rows: None,
                        actual_time_ms: None,
                        detail: detail.join("；"),
                        children: Vec::new(),
                    });
                    return;
                }
                for (key, child) in map {
                    if key == "cost_info" || key == "select_id" {
                        continue;
                    }
                    walk(child, nodes);
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, nodes);
                }
            }
            _ => {}
        }
    }
    walk(value, &mut nodes);
    if nodes.is_empty() {
        nodes.push(PlanNode {
            label: "查询块".into(),
            scan_type: "other".into(),
            detail: "计划中未识别到表访问节点，见原始计划".into(),
            ..Default::default()
        });
    }
    nodes
}

/// 解析计划查询结果为节点树。`result` 为 explain_sql 的执行结果。
pub fn parse_explain_result(
    kind: &str,
    original_sql: &str,
    analyze: bool,
    result: &QueryResult,
) -> Result<ExplainResult> {
    let canonical = workbench_kind(kind)?;
    let mut warnings = Vec::new();
    let (roots, raw) = match canonical {
        "postgres" | "duckdb" => {
            let cell = result
                .rows
                .first()
                .and_then(|r| r.first())
                .ok_or_else(|| DbError::Query("执行计划结果为空".into()))?;
            let plan_json: Value = match cell {
                Value::String(s) => serde_json::from_str(s)
                    .map_err(|e| DbError::Query(format!("计划 JSON 解析失败: {e}")))?,
                other => other.clone(),
            };
            let raw = serde_json::to_string_pretty(&plan_json).unwrap_or_default();
            let roots = plan_json
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("Plan").map(pg_node))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (roots, raw)
        }
        "mysql" | "doris" | "starrocks" => {
            if analyze || canonical != "mysql" {
                // EXPLAIN ANALYZE 输出文本树，逐行成节点保留原文
                let lines: Vec<String> = result
                    .rows
                    .iter()
                    .filter_map(|r| r.first())
                    .map(|c| match c {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect();
                let raw = lines.join("\n");
                let roots = lines
                    .iter()
                    .map(|line| PlanNode {
                        label: line.trim().trim_start_matches("->").trim().to_string(),
                        scan_type: scan_type_of(line).to_string(),
                        ..Default::default()
                    })
                    .collect();
                (roots, raw)
            } else {
                let cell = result
                    .rows
                    .first()
                    .and_then(|r| r.first())
                    .ok_or_else(|| DbError::Query("执行计划结果为空".into()))?;
                let plan_json: Value = match cell {
                    Value::String(s) => serde_json::from_str(s)
                        .map_err(|e| DbError::Query(format!("计划 JSON 解析失败: {e}")))?,
                    other => other.clone(),
                };
                let raw = serde_json::to_string_pretty(&plan_json).unwrap_or_default();
                (mysql_node(&plan_json), raw)
            }
        }
        "sqlite" => {
            // EXPLAIN QUERY PLAN: id, parent, notused, detail
            let mut nodes: Vec<(i64, i64, PlanNode)> = Vec::new();
            let mut raw_lines = Vec::new();
            for row in &result.rows {
                let id = row.first().and_then(|v| v.as_i64()).unwrap_or(0);
                let parent = row.get(1).and_then(|v| v.as_i64()).unwrap_or(0);
                let detail = row
                    .get(3)
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                raw_lines.push(detail.clone());
                let (label, table, index) = parse_sqlite_detail(&detail);
                nodes.push((
                    id,
                    parent,
                    PlanNode {
                        scan_type: scan_type_of(&label).to_string(),
                        label,
                        table,
                        index,
                        detail,
                        ..Default::default()
                    },
                ));
            }
            (build_tree(nodes), raw_lines.join("\n"))
        }
        _ => {
            // 通用文本计划（CH/TD/Cassandra tracing/Mongo explain/
            // ES profile/Redis 统计/SQLServer SHOWPLAN_XML）：
            // 逐行成节点，XML 计划抽 PhysicalOp/LogicalOp 属性。
            let lines: Vec<String> = result
                .rows
                .iter()
                .flat_map(|r| r.iter())
                .map(|c| match c {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .flat_map(|text| {
                    text.lines().map(str::to_string).collect::<Vec<_>>()
                })
                .filter(|l| !l.trim().is_empty())
                .collect();
            let raw = lines.join("\n");
            let mut roots: Vec<PlanNode> = Vec::new();
            if raw.contains("ShowPlanXML") || raw.contains("RelOp") {
                for chunk in raw.split("<RelOp").skip(1) {
                    let attr = |name: &str| -> Option<String> {
                        let needle = format!("{name}=\"");
                        chunk
                            .split(&needle)
                            .nth(1)
                            .and_then(|rest| rest.split('"').next())
                            .map(str::to_string)
                    };
                    let label = attr("PhysicalOp")
                        .unwrap_or_else(|| "算子".to_string());
                    roots.push(PlanNode {
                        scan_type: scan_type_of(&label).to_string(),
                        label,
                        estimated_rows: attr("EstimateRows")
                            .and_then(|v| v.parse().ok()),
                        cost: attr("EstimatedTotalSubtreeCost")
                            .and_then(|v| v.parse().ok()),
                        detail: attr("LogicalOp").unwrap_or_default(),
                        ..Default::default()
                    });
                }
            }
            if roots.is_empty() {
                roots = lines
                    .iter()
                    .map(|line| PlanNode {
                        label: line.trim().trim_start_matches("->").trim().to_string(),
                        scan_type: scan_type_of(line).to_string(),
                        detail: line.trim().to_string(),
                        ..Default::default()
                    })
                    .collect();
            }
            if roots.is_empty() {
                roots.push(PlanNode {
                    label: "计划为空".into(),
                    scan_type: "other".into(),
                    detail: "服务端未返回计划行，见原始输出".into(),
                    ..Default::default()
                });
            }
            (roots, raw)
        }
    };
    if !analyze {
        warnings.push("估算计划：未运行原语句，行数/代价为优化器估算".into());
    }
    Ok(ExplainResult {
        mode: if analyze { "actual" } else { "estimate" }.into(),
        sql: original_sql.to_string(),
        roots,
        raw,
        warnings,
    })
}

/// 多结果集计划解析：SQLServer `SET SHOWPLAN_XML ON; <sql>; OFF` 与
/// Cassandra `TRACING ON; <cql>; OFF` 都返回三段结果，计划在中间段，
/// 首尾段为空/affected。逐段解析后合并 roots/raw/warnings；空段跳过，
/// 全空才报错。单结果集与 parse_explain_result 等价。
pub fn parse_explain_results(
    kind: &str,
    original_sql: &str,
    analyze: bool,
    results: &[QueryResult],
) -> Result<ExplainResult> {
    let non_empty: Vec<&QueryResult> =
        results.iter().filter(|r| !r.rows.is_empty()).collect();
    if non_empty.is_empty() {
        return Err(DbError::Query("执行计划无结果".into()));
    }
    let mut merged: Option<ExplainResult> = None;
    for result in non_empty {
        let plan = parse_explain_result(kind, original_sql, analyze, result)?;
        match &mut merged {
            None => merged = Some(plan),
            Some(m) => {
                m.roots.extend(plan.roots);
                if !plan.raw.trim().is_empty() {
                    if !m.raw.trim().is_empty() {
                        m.raw.push('\n');
                    }
                    m.raw.push_str(&plan.raw);
                }
                for w in plan.warnings {
                    if !m.warnings.contains(&w) {
                        m.warnings.push(w);
                    }
                }
            }
        }
    }
    Ok(merged.expect("non_empty 已保证至少一段"))
}

fn parse_sqlite_detail(detail: &str) -> (String, Option<String>, Option<String>) {
    // 例: "SCAN users" / "SEARCH users USING INDEX idx_name (id=?)" /
    //     "SCAN users USING COVERING INDEX idx" / "USE TEMP B-TREE FOR ORDER BY"
    let words: Vec<&str> = detail.split_whitespace().collect();
    let table = words.get(1).map(|s| s.to_string());
    let index = detail
        .split("INDEX ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .map(|s| s.trim_matches(|c| c == '(' || c == ')').to_string());
    let label = if detail.starts_with("SCAN") && index.is_none() {
        "全表扫描 (SCAN)".to_string()
    } else if detail.starts_with("SEARCH") {
        "索引查找 (SEARCH)".to_string()
    } else if detail.starts_with("SCAN") {
        "索引扫描 (SCAN USING INDEX)".to_string()
    } else {
        detail.to_string()
    };
    (label, table, index)
}

fn build_tree(nodes: Vec<(i64, i64, PlanNode)>) -> Vec<PlanNode> {
    fn attach(
        parent_id: i64,
        nodes: &[(i64, i64, PlanNode)],
        seen: &mut Vec<i64>,
    ) -> Vec<PlanNode> {
        let mut out = Vec::new();
        for (id, parent, node) in nodes {
            if *parent == parent_id && !seen.contains(id) {
                seen.push(*id);
                let mut node = node.clone();
                node.children = attach(*id, nodes, seen);
                out.push(node);
            }
        }
        out
    }
    let mut seen = Vec::new();
    let mut roots = attach(0, &nodes, &mut seen);
    // parent 指向不存在节点的孤儿也保留
    for (id, _, node) in &nodes {
        if !seen.contains(id) {
            roots.push(node.clone());
        }
    }
    roots
}

/// 计划对比摘要（前后对比：总代价、估算行数、全表扫描增减）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanComparison {
    pub before_cost: Option<f64>,
    pub after_cost: Option<f64>,
    pub before_estimated_rows: Option<f64>,
    pub after_estimated_rows: Option<f64>,
    pub before_seq_scans: usize,
    pub after_seq_scans: usize,
    pub summary: Vec<String>,
}

fn plan_totals(roots: &[PlanNode]) -> (Option<f64>, Option<f64>, usize) {
    fn walk(node: &PlanNode, cost: &mut f64, rows: &mut f64, seq: &mut usize, has_cost: &mut bool, has_rows: &mut bool) {
        if let Some(c) = node.cost {
            *cost += c;
            *has_cost = true;
        }
        if let Some(r) = node.estimated_rows {
            *rows += r;
            *has_rows = true;
        }
        if node.scan_type == "seq_scan" {
            *seq += 1;
        }
        for child in &node.children {
            walk(child, cost, rows, seq, has_cost, has_rows);
        }
    }
    let (mut cost, mut rows, mut seq) = (0.0, 0.0, 0usize);
    let (mut has_cost, mut has_rows) = (false, false);
    for root in roots {
        walk(root, &mut cost, &mut rows, &mut seq, &mut has_cost, &mut has_rows);
    }
    (
        if has_cost { Some(cost) } else { None },
        if has_rows { Some(rows) } else { None },
        seq,
    )
}

pub fn compare_plans(before: &ExplainResult, after: &ExplainResult) -> PlanComparison {
    let (bc, br, bs) = plan_totals(&before.roots);
    let (ac, ar, aseq) = plan_totals(&after.roots);
    let mut summary = Vec::new();
    if let (Some(b), Some(a)) = (bc, ac) {
        summary.push(format!(
            "总代价 {b:.2} -> {a:.2}（{}）",
            if a < b { "降低" } else if a > b { "升高" } else { "不变" }
        ));
    }
    if let (Some(b), Some(a)) = (br, ar) {
        summary.push(format!("估算行数合计 {b:.0} -> {a:.0}"));
    }
    summary.push(format!("全表扫描节点 {bs} -> {aseq}"));
    if before.mode != after.mode {
        summary.push("注意：一个是估算计划、一个是实际执行，口径不同".into());
    }
    PlanComparison {
        before_cost: bc,
        after_cost: ac,
        before_estimated_rows: br,
        after_estimated_rows: ar,
        before_seq_scans: bs,
        after_seq_scans: aseq,
        summary,
    }
}
