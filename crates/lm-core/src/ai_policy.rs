//! AI Agent 权限策略纯逻辑（审计 A12/A14/A16）：always 规则的完整参数
//! 绑定与匹配、SQL/Shell 只读文本判定（从严）、工具证据脱敏。
//! 放 lm-core 是为了可单测且不依赖 Tauri/lm-ai；src-tauri 命令层调用。

use serde_json::{json, Map, Value};

use crate::guard::redact_str;
use crate::safety::normalize_id;
use crate::AiToolEvidence;

/// 参与 always 规则绑定的关键参数白名单：目标身份类参数全绑，
/// content/old_text/new_text/filter/pipeline 等内容类不绑（绑了规则
/// 永远命不中，且内容可能含敏感数据不该落进规则库）。
pub const SCOPE_KEYS: &[&str] = &[
    "asset_id", "path", "file_path", "from", "to", "local_path", "remote_path",
    "container_id", "target", "action", "tunnel_id", "url", "command", "sql",
    "database", "collection", "schema", "table", "kind", "shell_id", "pattern",
    "cwd", "host", "port", "is_dir", "recursive", "run_in_background",
];

const PATH_KEYS: &[&str] = &["path", "file_path", "from", "to", "local_path", "remote_path"];
const COMMAND_KEYS: &[&str] = &["command", "sql"];

fn arg_present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        _ => true,
    }
}

/// 从一次已批准的工具参数生成不可变 scope（A12）：只收白名单关键参数，
/// 字符串去首尾空白。scope 为空表示该工具没有可绑定的目标参数，
/// 调用方应拒绝保存 always 规则（空 scope 不作通配）。
pub fn canonical_scope(args: &Value) -> Value {
    let mut scope = Map::new();
    if let Some(obj) = args.as_object() {
        for key in SCOPE_KEYS {
            if let Some(v) = obj.get(*key).filter(|v| arg_present(v)) {
                let value = match v {
                    Value::String(s) => Value::String(s.trim().to_string()),
                    other => other.clone(),
                };
                scope.insert((*key).to_string(), value);
            }
        }
    }
    Value::Object(scope)
}

/// 路径词法规范化：统一分隔符、去掉 `.`、词法解析 `..`（不访问文件系统，
/// 远端路径同样适用）、去尾部斜杠（根路径保留）。
pub fn normalize_path_lexical(path: &str) -> String {
    let unified = path.trim().replace('\\', "/");
    let absolute = unified.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in unified.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// 路径组件边界匹配（A12）：`/a/b` 匹配 `/a/b` 与 `/a/b/c`，
/// 不匹配 `/a/bc`。空前缀永不匹配（不作通配）。
pub fn path_within(prefix: &str, path: &str) -> bool {
    if prefix.trim().is_empty() || path.trim().is_empty() {
        return false;
    }
    let prefix = normalize_path_lexical(prefix);
    let path = normalize_path_lexical(path);
    if prefix == "/" {
        return path.starts_with('/');
    }
    path == prefix
        || path
            .strip_prefix(&prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_command(cmd: &str) -> String {
    cmd.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 命令/SQL 前缀匹配加词边界（A12，旧规则用）：前缀后必须是空白且
/// 剩余部分不含语句分隔/重定向/命令替换，防 `git status; rm -rf /`
/// 这类借前缀夹带第二条命令。空前缀永不匹配。
pub fn command_prefix_match(prefix: &str, command: &str) -> bool {
    let prefix = normalize_command(prefix);
    let command = normalize_command(command);
    if prefix.is_empty() || command.is_empty() {
        return false;
    }
    if command == prefix {
        return true;
    }
    let Some(rest) = command.strip_prefix(&prefix) else {
        return false;
    };
    if !rest.starts_with(' ') {
        return false;
    }
    !rest.contains([';', '|', '&', '<', '>', '`', '\n', '\r'])
        && !rest.contains("$(")
        && !rest.contains("${")
}

fn scope_value_matches(key: &str, rule_value: &Value, arg_value: Option<&Value>) -> bool {
    let Some(arg_value) = arg_value.filter(|v| arg_present(v)) else {
        return false;
    };
    if key == "asset_id" {
        return match (rule_value.as_str(), arg_value.as_str()) {
            (Some(a), Some(b)) => normalize_id(a) == normalize_id(b),
            _ => false,
        };
    }
    if PATH_KEYS.contains(&key) {
        return match (rule_value.as_str(), arg_value.as_str()) {
            (Some(prefix), Some(path)) => path_within(prefix, path),
            _ => false,
        };
    }
    if COMMAND_KEYS.contains(&key) {
        // 新格式规则绑定的是完整已批准命令/SQL：精确匹配（空白规范化后），
        // 不再前缀放行，避免 `rm /tmp/a` 放行 `rm /tmp/a /etc/x`。
        return match (rule_value.as_str(), arg_value.as_str()) {
            (Some(a), Some(b)) => normalize_command(a) == normalize_command(b),
            _ => false,
        };
    }
    match (rule_value, arg_value) {
        (Value::String(a), Value::String(b)) => a.trim() == b.trim(),
        (a, b) => a == b,
    }
}

/// always 规则是否放行本次调用（A12）。
///
/// - 新格式（带 `scope` 对象）：scope 每个关键参数都必须命中，且本次
///   参数里不能出现 scope 未绑定的关键参数（多出 container_id/cwd 等
///   改变目标的参数即不放行）。空 scope 永不放行。
/// - 旧格式（path_prefix/command_prefix/asset_id）：按旧语义但收紧——
///   空 scope（只有 tool 或只有 asset_id）不再通配；路径按组件边界、
///   命令按词边界前缀；本次参数含旧规则无法绑定的目标参数
///   （container_id/target/url/tunnel_id/from/to 等未被 path_prefix 覆盖时）
///   不放行，用户重新批准后会生成新格式规则。
pub fn always_rule_matches(rule: &Value, tool: &str, args: &Value, now_secs: i64) -> bool {
    if rule.get("tool").and_then(Value::as_str) != Some(tool) {
        return false;
    }
    if let Some(exp) = rule.get("expires_at").and_then(Value::as_i64) {
        if exp > 0 && now_secs >= exp {
            return false;
        }
    }
    let empty = Map::new();
    let arg_obj = args.as_object().unwrap_or(&empty);

    if let Some(scope) = rule.get("scope").and_then(Value::as_object) {
        if scope.is_empty() {
            return false;
        }
        // 本次多出的关键参数未被绑定 -> 目标可能已变，不放行
        for key in SCOPE_KEYS {
            if !scope.contains_key(*key)
                && arg_obj.get(*key).is_some_and(arg_present)
            {
                return false;
            }
        }
        return scope
            .iter()
            .all(|(key, value)| scope_value_matches(key, value, arg_obj.get(key)));
    }

    // ---- 旧格式 ----
    let rule_asset = rule
        .get("asset_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let arg_asset = arg_obj
        .get("asset_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !rule_asset.is_empty() && normalize_id(rule_asset) != normalize_id(arg_asset) {
        return false;
    }
    let path_prefix = rule
        .get("path_prefix")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let command_prefix = rule
        .get("command_prefix")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // 空 scope / 只有 asset_id：旧版是通配，现一律不放行
    if path_prefix.is_none() && command_prefix.is_none() {
        return false;
    }
    // 旧规则绑不了的目标参数出现即不放行（容器/隧道/URL/双路径中
    // 未被 path_prefix 覆盖的部分由下面路径全覆盖检查兜底）
    for key in ["container_id", "target", "url", "tunnel_id", "shell_id"] {
        if arg_obj.get(key).is_some_and(arg_present) {
            return false;
        }
    }
    if let Some(prefix) = path_prefix {
        let paths: Vec<&str> = PATH_KEYS
            .iter()
            .filter_map(|k| arg_obj.get(*k).and_then(Value::as_str))
            .filter(|p| !p.trim().is_empty())
            .collect();
        if paths.is_empty() || !paths.iter().all(|p| path_within(prefix, p)) {
            return false;
        }
    }
    if let Some(prefix) = command_prefix {
        let cmd = COMMAND_KEYS
            .iter()
            .filter_map(|k| arg_obj.get(*k).and_then(Value::as_str))
            .find(|c| !c.trim().is_empty())
            .unwrap_or("");
        if !command_prefix_match(prefix, cmd) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// SQL / Shell 只读文本判定（A14 从严版）：剥注释、逐语句判定。
// 这仍是文本判定而非数据库/OS 级隔离，审批文案须明示。
// ---------------------------------------------------------------------------

/// 剥 SQL 注释（-- / # 行注释、/* */ 块注释），尊重单/双/反引号字符串。
pub fn strip_sql_comments(sql: &str) -> String {
    let bytes: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < bytes.len() {
        let c = bytes[i];
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                // '' 转义
                if q == '\'' && bytes.get(i + 1) == Some(&'\'') {
                    out.push('\'');
                    i += 2;
                    continue;
                }
                quote = None;
            } else if c == '\\' && q != '`' {
                if let Some(next) = bytes.get(i + 1) {
                    out.push(*next);
                    i += 2;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' | '`' => {
                quote = Some(c);
                out.push(c);
                i += 1;
            }
            '-' if bytes.get(i + 1) == Some(&'-') => {
                while i < bytes.len() && bytes[i] != '\n' {
                    i += 1;
                }
                out.push(' ');
            }
            '#' => {
                while i < bytes.len() && bytes[i] != '\n' {
                    i += 1;
                }
                out.push(' ');
            }
            '/' if bytes.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < bytes.len()
                    && !(bytes[i] == '*' && bytes.get(i + 1) == Some(&'/'))
                {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                out.push(' ');
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// 按分号拆语句（尊重引号），返回非空语句。
pub fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                if q == '\'' && chars.peek() == Some(&'\'') {
                    cur.push(chars.next().unwrap());
                } else {
                    quote = None;
                }
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => {
                quote = Some(c);
                cur.push(c);
            }
            ';' => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur = String::new();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

const SQL_WRITE_KEYWORDS: &[&str] = &[
    "insert", "update", "delete", "drop", "truncate", "alter", "create",
    "replace", "merge", "grant", "revoke", "call", "execute", "exec",
    "vacuum", "attach", "detach", "reindex", "copy", "lock", "rename",
    "load_extension", "load_file", "xp_cmdshell", "into",
];

fn sql_words(stmt: &str) -> Vec<String> {
    stmt.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// SQL 是否含写操作（文本判定，从严）：剥注释后逐语句看首词与写关键词，
/// `;` 后第二条语句同样判定；SELECT INTO / FOR UPDATE / EXPLAIN ANALYZE
/// （真执行）/ PRAGMA 赋值均算写。解析不出首词按写处理（fail-closed）。
pub fn sql_text_is_write(sql: &str) -> bool {
    let stripped = strip_sql_comments(sql);
    let statements = split_sql_statements(&stripped);
    if statements.is_empty() {
        return true;
    }
    for stmt in &statements {
        let words = sql_words(stmt);
        let Some(first) = words.first().map(String::as_str) else {
            return true;
        };
        let lower = stmt.to_ascii_lowercase();
        if lower.contains("for update")
            || lower.contains("for share")
            || lower.contains("into outfile")
            || lower.contains("into dumpfile")
        {
            return true;
        }
        let has_write_keyword = words
            .iter()
            .any(|w| SQL_WRITE_KEYWORDS.contains(&w.as_str()));
        let write = match first {
            "select" | "table" | "values" => {
                words.iter().any(|w| w == "into")
            }
            "show" | "describe" | "desc" | "use" => false,
            "explain" => {
                // EXPLAIN ANALYZE 真执行；普通 EXPLAIN 只看计划，
                // 但计划里含写语句也从严
                words.iter().any(|w| w == "analyze") || has_write_keyword
            }
            "with" => has_write_keyword,
            "pragma" => {
                stmt.contains('=')
                    || words.iter().any(|w| {
                        matches!(
                            w.as_str(),
                            "writable_schema" | "journal_mode" | "user_version"
                                | "application_id" | "foreign_keys" | "synchronous"
                        )
                    })
            }
            _ => true,
        };
        if write {
            return true;
        }
    }
    false
}

/// Shell 命令是否含写/副作用（文本判定，从严）：在只读首词启发式之外
/// 再拦组合符、重定向、find -delete/-exec、sed -i、解释器、xargs、
/// 网络下载工具、服务/容器写子命令等。返回 true 表示应走审批。
pub fn shell_text_is_write(command: &str) -> bool {
    let c = command.trim();
    if c.is_empty() {
        return true;
    }
    // 组合符/重定向/命令替换/后台：一律审批（管道组合面太大）
    if c.contains([';', '|', '>', '<', '`', '\n', '\r'])
        || c.contains("$(")
        || c.contains("${")
        || c.contains("&&")
        || c.contains("||")
        || c.contains('&')
    {
        return true;
    }
    let lower = c.to_ascii_lowercase();
    if [
        ".ssh", ".gnupg", ".aws", ".kube", ".lmdesk", ".env", "id_rsa",
        "id_ed25519", "credential", "secret", ".pem", "shadow", "sudoers",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    let tokens: Vec<&str> = c.split_whitespace().collect();
    let head_raw = tokens.first().copied().unwrap_or("");
    // 环境变量赋值前缀（FOO=bar cmd）隐藏真实命令，从严
    if head_raw.contains('=') && !head_raw.starts_with('-') {
        return true;
    }
    let head = head_raw.rsplit('/').next().unwrap_or(head_raw);
    let sub = tokens.get(1).copied().unwrap_or("");
    match head {
        "sudo" | "su" | "doas" | "xargs" | "tee" | "dd" | "chmod" | "chown"
        | "kill" | "killall" | "pkill" | "curl" | "wget" | "nc" | "netcat"
        | "ssh" | "scp" | "rsync" | "ftp" | "python" | "python3" | "perl"
        | "ruby" | "node" | "php" | "lua" | "env" | "eval" | "exec" | "source"
        | "." | "sh" | "bash" | "zsh" | "fish" | "powershell" | "pwsh" | "cmd"
        | "rm" | "mv" | "cp" | "mkdir" | "rmdir" | "touch" | "ln" | "truncate"
        | "install" | "mount" | "umount" | "reboot" | "shutdown" | "halt"
        | "poweroff" | "init" | "crontab" | "at" | "nohup" | "setsid" => true,
        "find" => tokens.iter().any(|t| {
            matches!(
                *t,
                "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint"
                    | "-fprintf" | "-fls"
            )
        }),
        "sed" => tokens
            .iter()
            .any(|t| *t == "-i" || t.starts_with("-i") && t.len() > 2),
        "awk" | "gawk" | "mawk" => {
            lower.contains("system(") || lower.contains("getline")
        }
        "sort" => tokens.iter().any(|t| *t == "-o" || t.starts_with("--output")),
        "systemctl" => !matches!(
            sub,
            "status" | "is-active" | "is-enabled" | "list-units" | "list-timers"
                | "show" | "cat" | "is-failed"
        ),
        "service" => sub != "status" && tokens.get(2).copied() != Some("status"),
        "docker" | "podman" | "kubectl" => !matches!(
            sub,
            "ps" | "images" | "inspect" | "logs" | "stats" | "version" | "info"
                | "get" | "describe" | "top" | "history" | "port" | "diff"
        ),
        "git" => !matches!(
            sub,
            "status" | "log" | "diff" | "show" | "branch" | "remote" | "rev-parse"
                | "describe" | "blame" | "ls-files" | "cat-file"
        ),
        "ls" | "cat" | "head" | "tail" | "pwd" | "whoami" | "id" | "date"
        | "df" | "du" | "free" | "ps" | "uname" | "hostname" | "uptime"
        | "echo" | "printf" | "which" | "type" | "stat" | "file" | "wc"
        | "grep" | "egrep" | "fgrep" | "rg" => false,
        // 未知首词 fail-closed：走审批而不是默认只读
        _ => true,
    }
}

// ---------------------------------------------------------------------------
// 工具证据（A16）：落库前脱敏/限长，只存摘要不存原始参数与结果。
// ---------------------------------------------------------------------------

pub const MAX_TOOL_EVIDENCE: usize = 64;

/// 清洗一条工具证据：工具名/状态限长，摘要脱敏并截断，
/// ledger_id/asset_id/error_kind 只保留标识形态。
pub fn sanitize_tool_evidence(items: &[AiToolEvidence]) -> Vec<AiToolEvidence> {
    items
        .iter()
        .take(MAX_TOOL_EVIDENCE)
        .filter(|e| !e.tool.trim().is_empty())
        .map(|e| {
            let cap = |s: &str, n: usize| -> String {
                s.trim().chars().take(n).collect()
            };
            let summary = redact_str(&e.summary);
            AiToolEvidence {
                tool: cap(&e.tool, 64),
                status: cap(&e.status, 32),
                ledger_id: e.ledger_id.as_deref().map(|v| cap(v, 128))
                    .filter(|v| !v.is_empty()),
                asset_id: e.asset_id.as_deref().map(|v| cap(v, 128))
                    .filter(|v| !v.is_empty()),
                error_kind: e.error_kind.as_deref().map(|v| cap(v, 64))
                    .filter(|v| !v.is_empty()),
                summary: summary.chars().take(240).collect(),
            }
        })
        .collect()
}

/// 把已完成工具证据渲染成给模型的系统备注（A16 防重复执行）。
/// 无证据返回 None。
pub fn tool_evidence_system_note(items: &[AiToolEvidence]) -> Option<String> {
    let items = sanitize_tool_evidence(items);
    if items.is_empty() {
        return None;
    }
    let mut note = String::from(
        "此前轮次已完成的工具操作记录（真实执行结果，不要重复执行；\
         除非用户明确要求或你已确认状态变化）：",
    );
    for e in items.iter().rev().take(32).collect::<Vec<_>>().into_iter().rev() {
        note.push_str(&format!("\n- {} 状态={}", e.tool, e.status));
        if let Some(asset) = &e.asset_id {
            note.push_str(&format!(" 资产={asset}"));
        }
        if let Some(ledger) = &e.ledger_id {
            note.push_str(&format!(" 文件账本={ledger}"));
        }
        if let Some(kind) = &e.error_kind {
            note.push_str(&format!(" 错误分类={kind}"));
        }
        if !e.summary.trim().is_empty() {
            note.push_str(&format!(" 摘要={}", e.summary.trim()));
        }
    }
    Some(note)
}

/// scope 摘要 JSON（审计/展示用，命令/SQL 只留首词防敏感参数进审计）。
pub fn scope_audit_summary(scope: &Value) -> Value {
    let mut out = Map::new();
    if let Some(obj) = scope.as_object() {
        for (k, v) in obj {
            if COMMAND_KEYS.contains(&k.as_str()) {
                let head = v.as_str().unwrap_or("")
                    .split_whitespace().next().unwrap_or("");
                out.insert(k.clone(), json!(format!("{head} …")));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_boundary() {
        assert!(path_within("/a/b", "/a/b"));
        assert!(path_within("/a/b", "/a/b/c.txt"));
        assert!(!path_within("/a/b", "/a/bc"));
        assert!(!path_within("/a/b", "/a/bc/d"));
        assert!(!path_within("", "/a/b"));
        assert!(path_within("/a/b/", "/a/b/c"));
        assert!(path_within("/a/x/../b", "/a/b/c"));
        assert!(!path_within("/a/b", "/a/b/../bc"));
        assert!(path_within("/", "/etc/hosts"));
    }

    #[test]
    fn command_prefix_word_boundary() {
        assert!(command_prefix_match("git status", "git status"));
        assert!(command_prefix_match("git status", "git status --short"));
        assert!(!command_prefix_match("git status", "git statusx"));
        assert!(!command_prefix_match("git status", "git status; rm -rf /"));
        assert!(!command_prefix_match("git status", "git status && rm x"));
        assert!(!command_prefix_match("", "ls"));
        assert!(!command_prefix_match("ls", "ls | tee /tmp/x"));
    }

    #[test]
    fn new_rule_binds_full_params() {
        let args = json!({"asset_id": "db1", "from": "/a/x", "to": "/a/y",
                          "content": "secret-content"});
        let scope = canonical_scope(&args);
        assert!(scope.get("content").is_none(), "内容不进 scope");
        let rule = json!({"tool": "move", "scope": scope, "expires_at": 9999999999i64});
        assert!(always_rule_matches(&rule, "move", &args, 100));
        // to 变了不放行
        assert!(!always_rule_matches(&rule, "move",
            &json!({"asset_id": "db1", "from": "/a/x", "to": "/etc/y"}), 100));
        // 资产变了不放行
        assert!(!always_rule_matches(&rule, "move",
            &json!({"asset_id": "db2", "from": "/a/x", "to": "/a/y"}), 100));
        // 多出未绑定关键参数不放行
        assert!(!always_rule_matches(&rule, "move",
            &json!({"asset_id": "db1", "from": "/a/x", "to": "/a/y", "cwd": "/tmp"}), 100));
        // 过期不放行
        assert!(!always_rule_matches(&rule, "move", &args, 9999999999));
        // 空 scope 不通配
        let empty = json!({"tool": "move", "scope": {}});
        assert!(!always_rule_matches(&empty, "move", &args, 100));
    }

    #[test]
    fn new_rule_command_exact_not_prefix() {
        let scope = canonical_scope(&json!({"command": "rm /tmp/a"}));
        let rule = json!({"tool": "bash", "scope": scope});
        assert!(always_rule_matches(&rule, "bash",
            &json!({"command": "rm   /tmp/a"}), 0));
        assert!(!always_rule_matches(&rule, "bash",
            &json!({"command": "rm /tmp/a /etc/passwd"}), 0));
    }

    #[test]
    fn legacy_rule_tightened() {
        // 只有 tool / 只有 asset：不再通配
        assert!(!always_rule_matches(&json!({"tool": "docker_action"}),
            "docker_action", &json!({"asset_id": "d1", "action": "remove",
            "target": "x"}), 0));
        assert!(!always_rule_matches(
            &json!({"tool": "docker_action", "asset_id": "d1"}),
            "docker_action", &json!({"asset_id": "d1", "action": "remove",
            "target": "x"}), 0));
        // 旧路径前缀按组件边界
        let rule = json!({"tool": "write", "path_prefix": "/a/b"});
        assert!(always_rule_matches(&rule, "write",
            &json!({"path": "/a/b/c.txt"}), 0));
        assert!(!always_rule_matches(&rule, "write",
            &json!({"path": "/a/bc.txt"}), 0));
        // 旧命令前缀词边界 + 不夹带
        let rule = json!({"tool": "bash", "command_prefix": "git status"});
        assert!(always_rule_matches(&rule, "bash",
            &json!({"command": "git status --short"}), 0));
        assert!(!always_rule_matches(&rule, "bash",
            &json!({"command": "git status; rm -rf /"}), 0));
        // 旧规则绑不了容器目标
        let rule = json!({"tool": "docker_exec", "command_prefix": "ls"});
        assert!(!always_rule_matches(&rule, "docker_exec",
            &json!({"asset_id": "d1", "container_id": "c1", "command": "ls"}), 0));
    }

    #[test]
    fn sql_write_text_judgement() {
        assert!(!sql_text_is_write("SELECT * FROM t WHERE id=1"));
        assert!(!sql_text_is_write("-- 注释\nSELECT 1"));
        assert!(!sql_text_is_write("/* x */ SELECT ';'"));
        assert!(sql_text_is_write("SELECT 1; DELETE FROM t"));
        assert!(sql_text_is_write("/*c*/ UPDATE t SET a=1"));
        assert!(sql_text_is_write("SELECT * INTO new_t FROM t"));
        assert!(sql_text_is_write("SELECT * FROM t FOR UPDATE"));
        assert!(sql_text_is_write("WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x"));
        assert!(sql_text_is_write("EXPLAIN ANALYZE DELETE FROM t"));
        assert!(!sql_text_is_write("EXPLAIN SELECT * FROM t"));
        assert!(sql_text_is_write("PRAGMA journal_mode=WAL"));
        assert!(sql_text_is_write(""));
        assert!(sql_text_is_write("GRANT ALL ON t TO u"));
    }

    #[test]
    fn shell_write_text_judgement() {
        assert!(!shell_text_is_write("ls -la /tmp"));
        assert!(!shell_text_is_write("git status"));
        assert!(shell_text_is_write("ls; rm -rf /tmp/x"));
        assert!(shell_text_is_write("find /tmp -delete"));
        assert!(shell_text_is_write("sed -i s/a/b/ /tmp/f"));
        assert!(shell_text_is_write("python3 -c 'import os'"));
        assert!(shell_text_is_write("FOO=bar ls"));
        assert!(shell_text_is_write("systemctl restart nginx"));
        assert!(!shell_text_is_write("systemctl status nginx"));
        assert!(shell_text_is_write("unknowncmd --flag"));
        assert!(shell_text_is_write("cat ~/.ssh/id_rsa"));
    }

    #[test]
    fn evidence_sanitize_and_note() {
        let items = vec![AiToolEvidence {
            tool: "write".into(),
            status: "done".into(),
            ledger_id: Some("ledger-1".into()),
            asset_id: None,
            error_kind: None,
            summary: "写入 /tmp/a password=hunter2secret".into(),
        }];
        let clean = sanitize_tool_evidence(&items);
        assert!(!clean[0].summary.contains("hunter2secret"), "{}", clean[0].summary);
        let note = tool_evidence_system_note(&items).unwrap();
        assert!(note.contains("write") && note.contains("ledger-1"));
        assert!(tool_evidence_system_note(&[]).is_none());
    }
}
