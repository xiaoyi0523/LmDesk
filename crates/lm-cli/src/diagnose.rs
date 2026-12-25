//! diagnose 子命令：经既有 IPC 向运行中的应用要结构化诊断计划
//! JSON（连接/认领/待审批/近 24 小时失败/计划步骤）；应用未运行或
//! 连接库未解锁时退化为本地计划（doctor 结果 + 未知项），仍输出
//! 同一结构，不编造应用侧数据。只读，不执行计划中的任何步骤。

use super::{data_of, doctor, fail, request_full, timeout_of, Parsed, EXIT_OK};
use serde_json::{json, Value};

/// 本地兜底计划：应用不可达时基于 doctor 检查组装。
/// C01：--id 与连接名分开保留（id 不塞进 name），scope 明示。
pub fn local_plan(reason: &str, name: Option<&str>,
    id: Option<&str>) -> Value {
    let (report, _all_ok) = doctor();
    let target = if name.is_some() || id.is_some() {
        json!({"asset_id": id, "name": name})
    } else {
        Value::Null
    };
    json!({
        "version": 1,
        "kind": "lmdesk.diagnose.plan",
        "generated_at": chrono::Local::now().timestamp(),
        "app": null,
        "target": target,
        "scope": if name.is_some() || id.is_some() {
            "target"
        } else {
            "global"
        },
        "summary": null,
        "target_summary": null,
        "incidents": [],
        "approvals": [],
        "unattributed": {"approvals": [], "incidents": [],
            "approvals_waiting": 0, "runs_failed_24h": 0},
        "doctor": report,
        "plan": [
            {"id": "start-app", "title": "打开 LmDesk 并解锁连接库",
             "mode": "manual", "requires_approval": false,
             "command_hint": "打开 LmDesk 后重试 diagnose",
             "evidence_refs": ["doctor"]},
            {"id": "check-status", "title": "确认应用与连接库状态",
             "mode": "read_only", "requires_approval": false,
             "command_hint": "lmdesk status --json",
             "evidence_refs": ["cli:status"]},
        ],
        "unknowns": [reason],
        "message": "应用不可达，已生成本地诊断计划（只读，未执行任何动作）",
    })
}

fn print_plan_text(plan: &Value) {
    println!("{}", plan["message"].as_str().unwrap_or("诊断计划"));
    if let Some(summary) = plan.get("summary").filter(|s| !s.is_null()) {
        println!(
            "全局：连接 {} 个 · 认领 {} 个 · 待审批 {} 个 · 近24小时失败 {} 个",
            summary["assets_total"], summary["claims_active"],
            summary["approvals_waiting"], summary["runs_failed_24h"]
        );
    }
    if let Some(steps) = plan["plan"].as_array() {
        for (i, step) in steps.iter().enumerate() {
            println!(
                "{}. [{}] {}{}",
                i + 1,
                step["mode"].as_str().unwrap_or("manual"),
                step["title"].as_str().unwrap_or(""),
                if step["requires_approval"].as_bool() == Some(true) {
                    "（需审批）"
                } else {
                    ""
                }
            );
            if let Some(hint) = step["command_hint"].as_str() {
                println!("   {hint}");
            }
        }
    }
    if let Some(unknowns) = plan["unknowns"].as_array() {
        for u in unknowns {
            if let Some(text) = u.as_str() {
                println!("未知：{text}");
            }
        }
    }
    println!("完整结构化计划：加 --json 输出");
}

/// diagnose 入口：可选目标连接名或 --id。应用侧计划优先；
/// 连接类错误（未运行/token/无响应）退化本地计划并仍返回 0，
/// 应用明确拒绝（如目标不存在、已锁定）按拒绝退出码返回。
pub fn run_diagnose(prog: &str, p: &Parsed) -> i32 {
    let name = p.positional.first().map(|s| s.as_str());
    match request_full("diagnose", name, p.id.as_deref(), None, timeout_of(p)) {
        Ok(v) => {
            let plan = data_of(&v);
            if p.json {
                println!("{}", json!({"ok": true, "status": "delivered",
                    "request_id": v.get("request_id").cloned().unwrap_or(Value::Null),
                    "data": plan}));
            } else {
                print_plan_text(&plan);
            }
            EXIT_OK
        }
        Err(e) if e.exit == super::EXIT_CONNECTION => {
            let plan = local_plan(&e.message, name, p.id.as_deref());
            if p.json {
                println!("{}", json!({"ok": true, "status": "local_fallback",
                    "request_id": Value::Null, "data": plan}));
            } else {
                print_plan_text(&plan);
            }
            EXIT_OK
        }
        Err(e) => fail(&e, p.json, prog, &p.cmd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_plan_is_structured_and_honest() {
        let plan = local_plan("应用未运行", Some("db1"), None);
        assert_eq!(plan["target"]["name"], "db1");
        assert!(plan["target"]["asset_id"].is_null());
        assert_eq!(plan["scope"], "target");
        // C01：--id 回退保留 id 类型，不塞进 name
        let plan = local_plan("应用未运行", None, Some("asset-123"));
        assert_eq!(plan["target"]["asset_id"], "asset-123");
        assert!(plan["target"]["name"].is_null());
        let plan = local_plan("应用未运行", None, None);
        assert!(plan["target"].is_null());
        assert_eq!(plan["scope"], "global");
        let plan = local_plan("应用未运行", Some("db1"), None);
        assert_eq!(plan["kind"], "lmdesk.diagnose.plan");
        assert!(plan["app"].is_null());
        assert!(plan["summary"].is_null());
        assert_eq!(plan["unknowns"][0], "应用未运行");
        assert!(plan["plan"].as_array().unwrap().iter()
            .all(|s| s["mode"].is_string() && s["requires_approval"].is_boolean()));
    }
}
