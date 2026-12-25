#[cfg(test)]
use super::*;
use serde_json::json;

    #[test]
    fn small_result_unchanged() {
        let mut store = ResultStore::new();
        let out = compact_tool_result("execute_sql", "ok 3 rows", false, &mut store);
        assert_eq!(out.text, "ok 3 rows");
        assert_eq!(out.saved_chars, 0);
        assert!(out.ref_id.is_none());
    }

    #[test]
    fn json_rows_compressed_and_fetchable() {
        let rows: Vec<Value> = (0..500)
            .map(|i| json!({"id": i, "name": format!("user-{i}"), "balance": i * 10}))
            .collect();
        let text = serde_json::to_string_pretty(&rows).unwrap();
        let mut store = ResultStore::new();
        let out = compact_tool_result("execute_sql", &text, false, &mut store);
        assert!(out.saved_chars > 5_000, "saved={}", out.saved_chars);
        assert!(out.text.contains("共 500 行"));
        assert!(out.text.contains("id, name, balance") || out.text.contains("balance"));
        let ref_id = out.ref_id.expect("ref");
        let fetched = store.fetch(&ref_id, 0, 100).unwrap();
        assert!(fetched.contains("user-0") || fetched.contains("\"id\""));
        assert!(fetched.contains("继续取用 offset=100"));
    }

    #[test]
    fn log_lines_dedup_errors_kept() {
        let mut text = String::new();
        for i in 0..200 {
            text.push_str(&format!("2026-12-25 INFO heartbeat {i} ok padding padding\n"));
        }
        for _ in 0..50 {
            text.push_str("2026-12-25 ERROR connection timeout to db\n");
        }
        let mut store = ResultStore::new();
        let out = compact_tool_result("docker_logs", &text, false, &mut store);
        assert!(out.text.contains("共 250 行"));
        assert!(out.text.contains("错误 50 行"));
        assert!(out.text.contains("重复 50 次"));
        assert!(out.saved_chars > 3_000);
    }

    #[test]
    fn dedup_and_diff() {
        let mut tracker = DedupTracker::new();
        tracker.register("第 1 步 execute_sql", "a\nb\nc");
        assert_eq!(tracker.duplicate_of("a\nb\nc"), Some("第 1 步 execute_sql"));
        assert!(tracker.duplicate_of("x").is_none());
        let old = tracker.swap_call_result("bash:{}", "line1\nline2");
        assert!(old.is_none());
        let old = tracker
            .swap_call_result("bash:{}", "line1\nline3")
            .unwrap();
        let diff = diff_summary(&old, "line1\nline3");
        assert!(diff.contains("新增 1 行"));
        assert!(diff.contains("line3"));
    }

    #[test]
    fn history_compacts_and_dedups() {
        let big = "x".repeat(9_000);
        let para = "表结构".repeat(300);
        let mut messages = vec![
            json!({"role":"system","content": format!("规则\n\n{para}")}),
            json!({"role":"user","content": format!("问题一\n\n{para}")}),
            json!({"role":"tool","tool_call_id":"a","content": big}),
            json!({"role":"tool","tool_call_id":"b","content": big}),
        ];
        let mut store = ResultStore::new();
        let saved = compact_history(&mut messages, &mut store);
        assert!(saved > 9_000, "saved={saved}");
        assert!(messages[1]["content"]
            .as_str()
            .unwrap()
            .contains("未重复携带"));
        assert!(messages[3]["content"]
            .as_str()
            .unwrap()
            .contains("完全相同"));
    }
