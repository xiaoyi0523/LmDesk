use super::*;

#[test]
fn thirty_six_tools_unique_and_schemas_valid() {
    let defs = tool_definitions(None);
    assert_eq!(defs.len(), 36);
    assert_eq!(TOOL_NAMES.len(), 36);
    let mut names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, TOOL_NAMES.to_vec());
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 36, "工具名不能重复");
    for d in &defs {
        assert!(!d.description.is_empty(), "{}", d.name);
        assert_eq!(d.parameters["type"], "object", "{}", d.name);
        let openai = d.to_openai();
        assert_eq!(openai["type"], "function");
        assert_eq!(openai["function"]["name"], d.name);
    }
    // 子集过滤
    let subset = tool_definitions(Some(&["bash".into(), "不存在".into()]));
    assert_eq!(subset.len(), 1);
    assert_eq!(subset[0].name, "bash");
}

#[test]
fn classify_readonly_vs_dangerous() {
    use super::ApprovalDecision::*;
    let direct = |name: &str, args: Value| {
        assert_eq!(classify_tool(name, &args), Direct, "{name} {args}");
    };
    let approve = |name: &str, args: Value| {
        assert!(
            matches!(classify_tool(name, &args), Approve(_)),
            "{name} {args} 应审批"
        );
    };
    direct("execute_sql", json!({"sql": "SELECT * FROM t WHERE x='drop table y'"}));
    direct("execute_sql", json!({"sql": "WITH c AS (SELECT 1) SELECT * FROM c"}));
    approve("execute_sql", json!({"sql": "UPDATE t SET a=1"}));
    approve("execute_sql", json!({"sql": "SELECT 1; DROP TABLE t"}));
    approve("execute_sql", json!({"sql": "WITH c AS (DELETE FROM t RETURNING *) SELECT * FROM c"}));
    direct("redis_command", json!({"command": "GET k\nHGETALL h"}));
    approve("redis_command", json!({"command": "SET k v"}));
    approve("redis_command", json!({"command": "GET k\nFLUSHALL"}));
    direct("bash", json!({"command": "ls -la /var/log"}));
    direct("bash", json!({"command": "df -h"}));
    direct("bash", json!({"command": "systemctl status nginx"}));
    approve("bash", json!({"command": "ls -la | grep x"}));
    approve("bash", json!({"command": "cat ~/.ssh/id_rsa"}));
    approve("bash", json!({"command": "rm -rf /tmp/x"}));
    approve("bash", json!({"command": "sudo ls"}));
    approve("bash", json!({"command": "find /tmp -name '*.log' -delete"}));
    approve("bash", json!({"command": "sed -i 's/a/b/' f.txt"}));
    direct("read", json!({"path": "/tmp/a.txt"}));
    approve("read", json!({"path": "/home/u/.ssh/id_rsa"}));
    approve("write", json!({"path": "/tmp/a.txt", "content": "x"}));
    approve("delete", json!({"path": "/tmp/a.txt"}));
    direct("mongo_query", json!({"filter": {"a": 1}}));
    approve("mongo_query", json!({"pipeline": [{"$out": "x"}]}));
    direct("render_chart", json!({}));
    assert!(matches!(classify_tool("nope", &json!({})), Block(_)));
}

#[test]
fn chart_validation_and_diff() {
    let ok = validate_chart(&json!({
        "title": "销量", "chart_type": "bar",
        "labels": ["一月", "二月"],
        "series": [{"name": "订单", "data": [3, 5]}],
    }))
    .unwrap();
    assert_eq!(ok["chart_type"], "bar");
    assert!(validate_chart(&json!({"title": "x", "labels": ["a"], "series": [{"name": "s", "data": [1, 2]}]})).is_err());
    assert!(validate_chart(&json!({"title": "", "labels": ["a"], "series": [{"name": "s", "data": [1]}]})).is_err());

    let diff = unified_diff("a.txt", "one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n");
    assert!(diff.contains("-two"), "{diff}");
    assert!(diff.contains("+TWO"), "{diff}");
    assert!(diff.contains("+four"), "{diff}");
    assert!(unified_diff("a.txt", "same\n", "same\n").contains("无变化"));
}
