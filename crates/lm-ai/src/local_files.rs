//! 本机文件工具执行（read/write/edit/delete/glob/grep/ls/mkdir/move/copy）。
//!
//! 安全边界：grep/glob 遍历时跳过密钥类敏感文件与 .git；read 敏感
//! 路径由审批分类先行把关（见 tools::classify_tool），这里不重复拦截
//! （用户批准后可读）。delete 拒绝删根目录/家目录本身。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::agent::{AgentEvent, ToolOutcome};
use crate::tools::{path_is_sensitive, unified_diff};

/// read 单次返回上限（字符）。
const READ_CAP: usize = 256_000;
/// grep/glob 扫描文件数上限。
const SCAN_CAP: usize = 20_000;
/// glob/grep 结果条数上限。
const RESULT_CAP: usize = 500;
const GREP_MATCH_CAP: usize = 200;

pub fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}
pub fn arg_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}
pub fn arg_u64(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| v.as_u64())
}

/// 展开 ~ 与 ~/ 前缀（模型常写家目录相对路径）。
pub fn expand_home(path: &str) -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    if path == "~" {
        return PathBuf::from(home);
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

fn require_path(args: &Value, key: &str) -> Result<PathBuf, String> {
    let raw = arg_str(args, key).trim();
    if raw.is_empty() {
        return Err(format!("缺少参数 {key}"));
    }
    Ok(expand_home(raw))
}

fn file_changes(changes: Value) -> AgentEvent {
    AgentEvent::FileChanges { changes }
}

pub fn read_file(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    let meta = std::fs::metadata(&path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} 是目录，列目录请用 ls", path.display()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    if bytes.contains(&0) {
        return Err(format!("{} 是二进制文件，read 只读文本", path.display()));
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let offset = arg_u64(args, "offset").unwrap_or(1).max(1) as usize;
    let limit = arg_u64(args, "limit").map(|v| v as usize);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let start = (offset - 1).min(total);
    let end = match limit {
        Some(n) => (start + n).min(total),
        None => total,
    };
    let mut body: String = lines[start..end]
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}\t{line}", start + i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let mut note = String::new();
    if body.chars().count() > READ_CAP {
        body = body.chars().take(READ_CAP).collect();
        note = format!(
            "\n（内容过长已截断，共 {total} 行；用 offset/limit 分段读）"
        );
    } else if end < total || start > 0 {
        note = format!("\n（共 {total} 行，本次返回第 {}–{} 行）", start + 1, end);
    }
    Ok(ToolOutcome::ok(format!("{}{note}", body)))
}

pub fn write_file(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    let content = arg_str(args, "content");
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!(
                "父目录不存在：{}（先用 mkdir 建目录）",
                parent.display()
            ));
        }
    }
    let old = std::fs::read_to_string(&path).ok();
    std::fs::write(&path, content).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    let action = if old.is_some() { "modified" } else { "created" };
    let mut outcome = ToolOutcome::ok(format!(
        "已{} {}（{} 字节）",
        if action == "created" { "新建" } else { "覆盖写入" },
        path.display(),
        content.len()
    ))
    .with_event(file_changes(json!([{
        "path": path.display().to_string(),
        "action": action,
        "bytes": content.len(),
    }])));
    if let Some(old_text) = old {
        if old_text.len() <= READ_CAP && content.len() <= READ_CAP {
            outcome = outcome.with_event(AgentEvent::Diff {
                path: path.display().to_string(),
                diff: unified_diff(&path.display().to_string(), &old_text, content),
            });
        }
    }
    Ok(outcome)
}

pub fn edit_file(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    let old_text = arg_str(args, "old_text");
    let new_text = arg_str(args, "new_text");
    if old_text.is_empty() {
        return Err("edit 缺少 old_text".to_string());
    }
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let count = content.matches(old_text).count();
    if count == 0 {
        return Err(format!(
            "{} 中找不到 old_text（注意空白与换行需完全一致，先 read 确认原文）",
            path.display()
        ));
    }
    if count > 1 {
        return Err(format!(
            "old_text 在 {} 中出现 {count} 次，edit 要求唯一匹配，请带上更多上下文",
            path.display()
        ));
    }
    let updated = content.replacen(old_text, new_text, 1);
    std::fs::write(&path, &updated).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    Ok(ToolOutcome::ok(format!("已修改 {}", path.display()))
        .with_event(file_changes(json!([{
            "path": path.display().to_string(),
            "action": "modified",
            "bytes": updated.len(),
        }])))
        .with_event(AgentEvent::Diff {
            path: path.display().to_string(),
            diff: unified_diff(&path.display().to_string(), &content, &updated),
        }))
}

pub fn delete_path(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    let display = path.display().to_string();
    // 硬拒绝：根目录、家目录本身、. / ..
    let canonical = std::fs::canonicalize(&path)
        .map_err(|e| format!("删除 {display} 失败：{e}"))?;
    let home = expand_home("~");
    let home_canonical = std::fs::canonicalize(&home).unwrap_or(home);
    if canonical.parent().is_none() || canonical == home_canonical {
        return Err(format!("拒绝删除 {display}（根目录/家目录本身不允许删除）"));
    }
    let meta = std::fs::metadata(&canonical).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        if arg_bool(args, "recursive") {
            std::fs::remove_dir_all(&canonical)
                .map_err(|e| format!("删除目录 {display} 失败：{e}"))?;
        } else {
            std::fs::remove_dir(&canonical).map_err(|e| {
                format!("删除目录 {display} 失败：{e}（非空目录需 recursive=true）")
            })?;
        }
    } else {
        std::fs::remove_file(&canonical)
            .map_err(|e| format!("删除 {display} 失败：{e}"))?;
    }
    Ok(ToolOutcome::ok(format!("已删除 {display}")).with_event(file_changes(json!([{
        "path": display, "action": "deleted",
    }]))))
}

pub fn list_dir(args: &Value) -> Result<ToolOutcome, String> {
    let raw = arg_str(args, "path").trim();
    let dir = if raw.is_empty() {
        expand_home("~")
    } else {
        expand_home(raw)
    };
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| format!("列目录 {} 失败：{e}", dir.display()))?;
    let mut items: Vec<Value> = Vec::new();
    for entry in entries.flatten() {
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        items.push(json!({
            "name": entry.file_name().to_string_lossy(),
            "path": entry.path().display().to_string(),
            "is_dir": is_dir,
            "size": if is_dir { 0 } else { meta.as_ref().map(|m| m.len()).unwrap_or(0) },
        }));
        if items.len() >= RESULT_CAP {
            break;
        }
    }
    items.sort_by(|a, b| {
        let dir_rank = |v: &Value| if v["is_dir"].as_bool().unwrap_or(false) { 0 } else { 1 };
        dir_rank(a)
            .cmp(&dir_rank(b))
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    Ok(ToolOutcome::ok(
        serde_json::to_string_pretty(&json!({
            "path": dir.display().to_string(),
            "entries": items,
        }))
        .unwrap_or_default(),
    ))
}

pub fn make_dir(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("新建目录 {} 失败：{e}", path.display()))?;
    Ok(ToolOutcome::ok(format!("已新建目录 {}", path.display())).with_event(
        file_changes(json!([{"path": path.display().to_string(), "action": "created"}])),
    ))
}

fn copy_recursive(from: &Path, to: &Path) -> Result<u64, String> {
    let meta = std::fs::metadata(from).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
        let mut total = 0u64;
        for entry in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
            total += copy_recursive(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(total)
    } else {
        std::fs::copy(from, to).map_err(|e| e.to_string())
    }
}

pub fn move_path(args: &Value) -> Result<ToolOutcome, String> {
    let from = require_path(args, "from")?;
    let to = require_path(args, "to")?;
    if to.exists() {
        return Err(format!("目标已存在：{}（不覆盖，先 delete 或换目标）", to.display()));
    }
    if std::fs::rename(&from, &to).is_err() {
        // 跨文件系统：复制后删源
        copy_recursive(&from, &to)?;
        if from.is_dir() {
            std::fs::remove_dir_all(&from).map_err(|e| e.to_string())?;
        } else {
            std::fs::remove_file(&from).map_err(|e| e.to_string())?;
        }
    }
    Ok(ToolOutcome::ok(format!(
        "已移动 {} → {}",
        from.display(),
        to.display()
    ))
    .with_event(file_changes(json!([
        {"path": from.display().to_string(), "action": "deleted"},
        {"path": to.display().to_string(), "action": "created"},
    ]))))
}

pub fn copy_path(args: &Value) -> Result<ToolOutcome, String> {
    let from = require_path(args, "from")?;
    let to = require_path(args, "to")?;
    if to.exists() {
        return Err(format!("目标已存在：{}（不覆盖，先 delete 或换目标）", to.display()));
    }
    let bytes = copy_recursive(&from, &to)?;
    Ok(ToolOutcome::ok(format!(
        "已复制 {} → {}（{bytes} 字节）",
        from.display(),
        to.display()
    ))
    .with_event(file_changes(json!([{
        "path": to.display().to_string(), "action": "created", "bytes": bytes,
    }]))))
}

/// 单段通配匹配（* 任意串、? 单字符），DP 实现。
fn segment_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut dp = vec![vec![false; t.len() + 1]; p.len() + 1];
    dp[0][0] = true;
    for i in 1..=p.len() {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=p.len() {
        for j in 1..=t.len() {
            dp[i][j] = match p[i - 1] {
                '*' => dp[i - 1][j] || dp[i][j - 1],
                '?' => dp[i - 1][j - 1],
                c => c == t[j - 1] && dp[i - 1][j - 1],
            };
        }
    }
    dp[p.len()][t.len()]
}

/// 路径通配匹配：按 / 分段，`**` 匹配零到多段。
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let seg: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    fn rec(pat: &[&str], seg: &[&str]) -> bool {
        if pat.is_empty() {
            return seg.is_empty();
        }
        if pat[0] == "**" {
            return (0..=seg.len()).any(|skip| rec(&pat[1..], &seg[skip..]));
        }
        !seg.is_empty() && segment_match(pat[0], seg[0]) && rec(&pat[1..], &seg[1..])
    }
    rec(&pat, &seg)
}

fn walk_files(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= SCAN_CAP {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // 跳过 .git 与敏感位置（密钥不进搜索结果）
            if name == ".git" || path_is_sensitive(&path.display().to_string()) {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if depth < max_depth {
                    stack.push((path, depth + 1));
                }
            } else if file_type.is_file() {
                out.push(path);
                if out.len() >= SCAN_CAP {
                    break;
                }
            }
        }
    }
    out
}

pub fn glob_files(args: &Value) -> Result<ToolOutcome, String> {
    let pattern = arg_str(args, "pattern").trim();
    if pattern.is_empty() {
        return Err("glob 缺少 pattern".to_string());
    }
    let raw_root = arg_str(args, "path").trim();
    // pattern 是绝对路径时，以其静态前缀为根、剩余为相对模式
    let (root, rel_pattern) = if pattern.starts_with('/') || pattern.starts_with("~/") {
        let expanded = expand_home(pattern);
        let text = expanded.display().to_string();
        let mut root = PathBuf::from("/");
        let mut rest: Vec<&str> = Vec::new();
        for seg in text.split('/').filter(|s| !s.is_empty()) {
            if rest.is_empty() && !seg.contains(['*', '?']) {
                root.push(seg);
            } else {
                rest.push(seg);
            }
        }
        (root, rest.join("/"))
    } else {
        let root = if raw_root.is_empty() {
            expand_home("~")
        } else {
            expand_home(raw_root)
        };
        (root, pattern.to_string())
    };
    if !root.is_dir() {
        return Err(format!("glob 起始目录不存在：{}", root.display()));
    }
    let mut hits: Vec<String> = Vec::new();
    for file in walk_files(&root, 16) {
        let rel = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .display()
            .to_string()
            .replace('\\', "/");
        if glob_match(&rel_pattern, &rel) {
            hits.push(file.display().to_string());
            if hits.len() >= RESULT_CAP {
                break;
            }
        }
    }
    hits.sort();
    let note = if hits.len() >= RESULT_CAP {
        format!("\n（结果达到上限 {RESULT_CAP} 条，已截断，请缩小范围）")
    } else {
        String::new()
    };
    Ok(ToolOutcome::ok(format!(
        "匹配 {} 个文件：\n{}{note}",
        hits.len(),
        hits.join("\n")
    )))
}

pub fn grep_files(args: &Value) -> Result<ToolOutcome, String> {
    let pattern = arg_str(args, "pattern");
    if pattern.is_empty() {
        return Err("grep 缺少 pattern".to_string());
    }
    let raw = arg_str(args, "path").trim();
    let root = if raw.is_empty() {
        expand_home("~")
    } else {
        expand_home(raw)
    };
    let insensitive = arg_bool(args, "case_insensitive");
    let needle = if insensitive {
        pattern.to_ascii_lowercase()
    } else {
        pattern.to_string()
    };
    let files: Vec<PathBuf> = if root.is_file() {
        vec![root.clone()]
    } else if root.is_dir() {
        walk_files(&root, 16)
    } else {
        return Err(format!("grep 路径不存在：{}", root.display()));
    };
    let mut matches: Vec<String> = Vec::new();
    for file in files {
        if matches.len() >= GREP_MATCH_CAP {
            break;
        }
        let Ok(meta) = std::fs::metadata(&file) else {
            continue;
        };
        if meta.len() > 1_000_000 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (index, line) in text.lines().enumerate() {
            let hay = if insensitive {
                line.to_ascii_lowercase()
            } else {
                line.to_string()
            };
            if hay.contains(&needle) {
                let shown: String = line.chars().take(300).collect();
                matches.push(format!("{}:{}:{}", file.display(), index + 1, shown.trim()));
                if matches.len() >= GREP_MATCH_CAP {
                    break;
                }
            }
        }
    }
    let note = if matches.len() >= GREP_MATCH_CAP {
        format!("\n（匹配达到上限 {GREP_MATCH_CAP} 条，已截断，请缩小范围）")
    } else {
        String::new()
    };
    Ok(ToolOutcome::ok(format!(
        "找到 {} 处匹配：\n{}{note}",
        matches.len(),
        matches.join("\n")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-local-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn file_tools_roundtrip() {
        let dir = temp_dir("files");
        let file = dir.join("a.txt");
        let file_arg = file.display().to_string();

        let out = write_file(&json!({"path": file_arg, "content": "one\ntwo\nthree\n"})).unwrap();
        assert!(out.content.contains("新建"), "{}", out.content);
        assert_eq!(out.events.len(), 1); // fileChanges（新建无 diff）

        let out = read_file(&json!({"path": file_arg, "offset": 2, "limit": 1})).unwrap();
        assert!(out.content.contains("2\ttwo"), "{}", out.content);

        let out = edit_file(&json!({
            "path": file_arg, "old_text": "two", "new_text": "TWO",
        }))
        .unwrap();
        assert_eq!(out.events.len(), 2); // fileChanges + diff
        assert!(edit_file(&json!({
            "path": file_arg, "old_text": "nope", "new_text": "x",
        }))
        .is_err());

        // 重复 old_text 拒绝
        write_file(&json!({"path": file_arg, "content": "x\nx\n"})).unwrap();
        assert!(edit_file(&json!({
            "path": file_arg, "old_text": "x", "new_text": "y",
        }))
        .is_err());

        let sub = dir.join("sub");
        make_dir(&json!({"path": sub.display().to_string()})).unwrap();
        let copied = sub.join("b.txt");
        copy_path(&json!({
            "from": file_arg, "to": copied.display().to_string(),
        }))
        .unwrap();
        assert!(copied.exists());
        // 目标已存在不覆盖
        assert!(copy_path(&json!({
            "from": file_arg, "to": copied.display().to_string(),
        }))
        .is_err());

        let moved = sub.join("c.txt");
        move_path(&json!({
            "from": copied.display().to_string(), "to": moved.display().to_string(),
        }))
        .unwrap();
        assert!(moved.exists() && !copied.exists());

        let out = list_dir(&json!({"path": dir.display().to_string()})).unwrap();
        assert!(out.content.contains("a.txt"), "{}", out.content);

        delete_path(&json!({"path": moved.display().to_string()})).unwrap();
        assert!(!moved.exists());
        // 非空目录无 recursive 报错，带 recursive 成功
        assert!(delete_path(&json!({"path": dir.display().to_string()})).is_err());
        delete_path(&json!({"path": dir.display().to_string(), "recursive": true})).unwrap();
        assert!(!dir.exists());
        // 根目录硬拒绝
        assert!(delete_path(&json!({"path": "/", "recursive": true})).is_err());
    }

    #[test]
    fn glob_and_grep() {
        assert!(glob_match("**/*.rs", "src/a/b.rs"));
        assert!(glob_match("*.rs", "a.rs"));
        assert!(!glob_match("*.rs", "src/a.rs"));
        assert!(glob_match("src/*/mod.rs", "src/x/mod.rs"));
        assert!(!glob_match("src/*/mod.rs", "src/x/y/mod.rs"));

        let dir = temp_dir("grep");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() { println!(\"needle\"); }\n").unwrap();
        std::fs::write(dir.join("src/lib.rs"), "// nothing\n").unwrap();
        std::fs::write(dir.join(".env"), "SECRET=needle\n").unwrap();

        let out = glob_files(&json!({
            "pattern": "**/*.rs", "path": dir.display().to_string(),
        }))
        .unwrap();
        assert!(out.content.contains("main.rs"), "{}", out.content);
        assert!(out.content.contains("lib.rs"), "{}", out.content);

        let out = grep_files(&json!({
            "pattern": "needle", "path": dir.display().to_string(),
        }))
        .unwrap();
        assert!(out.content.contains("main.rs:1"), "{}", out.content);
        // .env 敏感文件不进 grep 结果
        assert!(!out.content.contains(".env"), "{}", out.content);

        std::fs::remove_dir_all(&dir).ok();
    }
}
