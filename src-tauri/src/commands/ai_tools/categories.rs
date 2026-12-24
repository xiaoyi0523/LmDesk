use super::*;

/// 工具类别（3/4）：读写/命令/SQL/本机/硬敏感，裁决与静默共用口径。
pub(crate) struct ToolCategory {
    pub write: bool,
    pub local: bool,
    pub hard_sensitive: bool,
    pub production_sensitive: bool,
    pub needs_approval: bool,
    pub kind: &'static str, // read|write|sql_read|sql_write|command
    pub reason: String,
}
pub(crate) fn tool_category(name: &str, args: &serde_json::Value, asset_id: &str)
    -> ToolCategory {
    let has_asset = !asset_id.trim().is_empty();
    let path = ai_arg_str(args, "path");
    let sensitive_path = (!path.is_empty() && lm_ai::tools::path_is_sensitive(path))
        || ["from", "to", "local_path"].iter().any(|k| {
            let p = ai_arg_str(args, k);
            !p.is_empty() && lm_ai::tools::path_is_sensitive(p)
        });
    let base = |kind, write, local| ToolCategory {
        write, local, hard_sensitive: sensitive_path,
        production_sensitive: write, needs_approval: write || kind == "command",
        kind, reason: format!("{name} 需要审批"),
    };
    match name {
        "read" | "grep" | "ls" | "glob" => {
            let mut c = base("read", false, !has_asset);
            c.needs_approval = sensitive_path;
            c.reason = format!("访问敏感路径 {path}");
            c
        }
        "write" | "edit" | "delete" | "mkdir" | "move" | "copy" =>
            base("write", true, !has_asset),
        // scp_download 写本机（3）：归写 + 本机，不是只读
        "scp_download" => base("write", true, true),
        "scp_upload" => base("write", true, true),
        "execute_sql" => {
            let sql = ai_arg_str(args, "sql");
            if lm_ai::tools::sql_is_write(sql) {
                let mut c = base("sql_write", true, false);
                c.hard_sensitive = lm_ai::is_dangerous_sql(sql);
                c
            } else { base("sql_read", false, false) }
        }
        "redis_command" => {
            if lm_ai::tools::redis_is_write(ai_arg_str(args, "command")) {
                base("sql_write", true, false)
            } else { base("sql_read", false, false) }
        }
        "mongo_query" => {
            let text = args.to_string();
            let write = text.contains("\"$out\"") || text.contains("\"$merge\"");
            base(if write { "sql_write" } else { "sql_read" }, write, false)
        }
        "bash" | "docker_exec" | "docker_action" => {
            let mut c = base("command", true, !has_asset);
            let cmd = ai_arg_str(args, "command");
            c.hard_sensitive = lm_ai::is_dangerous_command(cmd);
            c
        }
        "killShell" => {
            let mut c = base("command", true, !has_asset);
            c.hard_sensitive = args.get("pid").is_some();
            c
        }
        // A14：bashOutput 只读但归属由 handle 决定（local 由实际目标覆盖）
        "bashOutput" => {
            let mut c = base("read", false, !has_asset);
            c.needs_approval = false;
            c
        }
        "ssh_tunnel_status" => {
            let mut c = base("read", false, true);
            c.needs_approval = false;
            c
        }
        "webfetch" | "webSearch" => {
            let mut c = base("read", false, true);
            c.hard_sensitive = matches!(
                lm_ai::local_web::fetch_url_risk_resolved(ai_arg_str(args, "url")),
                lm_ai::local_web::FetchRisk::Private(_));
            c.needs_approval = c.hard_sensitive;
            c
        }
        "ssh_tunnel_start" | "ssh_tunnel_stop" => base("command", true, true),
        _ => base("read", false, false),
    }
}
