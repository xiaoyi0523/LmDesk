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

/// 原子写：临时文件 + fsync + rename（7），中途杀进程原文件完整。
pub fn atomic_write(path: &Path, content: &[u8]) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let tmp = parent.join(format!(".lmdesk-tmp-{}-{}",
        std::process::id(), std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(content).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    #[cfg(unix)] if let Ok(m) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp,
            std::fs::Permissions::from_mode(m.permissions().mode()));
    }
    std::fs::rename(&tmp, path).map_err(|e| { let _ = std::fs::remove_file(&tmp); e.to_string() })
}
/// 变更前账本快照（1/7）：超限且未确认不可撤销时拒绝写入。
fn ledger_before(args: &Value, path: &Path)
    -> Result<Option<crate::file_ledger::LedgerEntry>, String> {
    match crate::file_ledger::snapshot_before(path) {
        Ok(e) => Ok(Some(e)),
        Err(e) if arg_bool(args, "allow_irreversible") => {
            let _ = e; Ok(None)
        }
        Err(e) => Err(format!("{e}；确认不可撤销请带 allow_irreversible=true 重新调用")),
    }
}
/// mark_after 保存失败要能感知（A18）：文件已变更不回滚，
/// 把警告拼进成功结果告知用户撤销可能冲突，而不是静默吞掉。
fn mark_after_warn(ledger: &mut Option<crate::file_ledger::LedgerEntry>) -> String {
    match ledger {
        Some(e) => match crate::file_ledger::mark_after(e) {
            Ok(()) => String::new(),
            Err(err) => format!("\n（警告：文件已变更，但账本状态保存失败，撤销可能冲突：{err}）"),
        },
        None => String::new(),
    }
}
fn file_changes(changes: Value) -> AgentEvent {
    AgentEvent::FileChanges { changes }
}

pub fn read_file(args: &Value) -> Result<ToolOutcome, String> {
    let path = require_path(args, "path")?;
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} 是目录，列目录请用 ls", path.display()));
    }
    if !meta.is_file() && !meta.file_type().is_symlink() {
        return Err(format!("{} 不是常规文件（FIFO/设备文件拒绝读取，防阻塞/OOM）", path.display()));
    }
    // 流式分块读（7）：只读需要的行范围 + 上限，不整文件入内存
    use std::io::{BufRead as _, Read as _};
    let file = std::fs::File::open(&path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let offset = arg_u64(args, "offset").unwrap_or(1).max(1) as usize;
    let limit = arg_u64(args, "limit").map(|v| v as usize);
    let mut reader = std::io::BufReader::new(file.take(64 * 1024 * 1024));
    let mut body_lines: Vec<String> = Vec::new();
    let mut total = 0usize; let mut bytes_read = 0usize; let mut binary = false;
    // 累计字节增量维护（A18），不再每行重算 body 总长。
    let mut body_bytes = 0usize;
    // 命中 limit/上限后提前停止扫描（A18）；小文件（≤1MiB）扫完给总行数，
    // 大文件不再为统计行数扫到 64MiB。
    // 用跟随链接的实际文件大小判断（symlink_metadata 的 len 只是目标路径长度）。
    let scan_all = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(meta.len())
        <= 1024 * 1024;
    let mut stopped_early = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(n) => {
                total += 1; bytes_read += n;
                if line.contains(&0) { binary = true; break; }
                if total >= offset && limit.map(|l| body_lines.len() < l).unwrap_or(true)
                    && body_bytes <= READ_CAP {
                    let formatted = format!("{}\t{}",
                        total, String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']));
                    body_bytes += formatted.len() + 1;
                    body_lines.push(formatted);
                }
                if !scan_all && total >= offset
                    && (limit.map(|l| body_lines.len() >= l).unwrap_or(false)
                        || body_bytes > READ_CAP) {
                    stopped_early = true;
                    break;
                }
                if bytes_read > 64 * 1024 * 1024 { break; }
            }
            Err(e) => return Err(format!("读取 {} 失败：{e}", path.display())),
        }
    }
    if binary { return Err(format!("{} 是二进制文件，read 只读文本", path.display())); }
    let mut body = body_lines.join("\n");
    let mut note = String::new();
    if body.chars().count() > READ_CAP {
        body = body.chars().take(READ_CAP).collect();
        note = if stopped_early {
            "\n（内容过长已截断，未扫描全文；用 offset/limit 分段读）".to_string()
        } else {
            format!("\n（内容过长已截断，共 {total} 行；用 offset/limit 分段读）")
        };
    } else if stopped_early {
        note = "\n（已达 limit 提前停止扫描，未统计总行数；用 offset/limit 分段读）".to_string();
    } else if offset > 1 || limit.is_some() {
        note = format!("\n（共 {total} 行，本次从第 {offset} 行起）");
    }
    Ok(ToolOutcome::ok(format!("{body}{note}")))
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
    // 先查大小再读旧内容（A18）：旧内容只为 diff，超上限不整文件读入。
    let existed = std::fs::symlink_metadata(&path).is_ok();
    let old = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= READ_CAP as u64 => {
            std::fs::read_to_string(&path).ok()
        }
        _ => None,
    };
    let mut ledger = ledger_before(args, &path)?;
    atomic_write(&path, content.as_bytes())
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    let warn = mark_after_warn(&mut ledger);
    let action = if existed { "modified" } else { "created" };
    let mut outcome = ToolOutcome::ok(format!(
        "已{} {}（{} 字节）{warn}",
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
    // 先查大小再读整文件（A18）：超账本上限且未确认不可撤销时提前拒绝，
    // 不把大文件读进内存后才发现不可撤销；64MiB 为 edit 硬上限。
    if let Ok(m) = std::fs::metadata(&path) {
        if m.is_file() && m.len() > 64 * 1024 * 1024 {
            return Err(format!("{} 有 {} 字节，超过 edit 上限 64MiB，请用 read 分段查看后改用 write 分段处理",
                path.display(), m.len()));
        }
        if m.is_file() && m.len() > crate::file_ledger::LEDGER_FILE_CAP
            && !arg_bool(args, "allow_irreversible") {
            return Err(format!("文件 {} 字节超过可撤销上限 {} 字节，写入将不可撤销，需确认；确认不可撤销请带 allow_irreversible=true 重新调用",
                m.len(), crate::file_ledger::LEDGER_FILE_CAP));
        }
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
    let mut ledger = ledger_before(args, &path)?;
    atomic_write(&path, updated.as_bytes())
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    let warn = mark_after_warn(&mut ledger);
    Ok(ToolOutcome::ok(format!("已修改 {}{warn}", path.display()))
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
    // 符号链接只删链接本身（7）；删目标须 delete_target=true 单独审批
    if std::fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(false)
        && !arg_bool(args, "delete_target") {
        let mut ledger = ledger_before(args, &path)?;
        std::fs::remove_file(&path).map_err(|e| format!("删除链接 {display} 失败：{e}"))?;
        let warn = mark_after_warn(&mut ledger);
        return Ok(ToolOutcome::ok(format!("已删除符号链接 {display}（目标未动）{warn}"))
            .with_event(file_changes(json!([{"path": display, "action": "deleted"}]))));
    }
    // 硬拒绝：根目录、家目录本身、. / ..
    let canonical = std::fs::canonicalize(&path)
        .map_err(|e| format!("删除 {display} 失败：{e}"))?;
    let home = expand_home("~");
    let home_canonical = std::fs::canonicalize(&home).unwrap_or(home);
    if canonical.parent().is_none() || canonical == home_canonical {
        return Err(format!("拒绝删除 {display}（根目录/家目录本身不允许删除）"));
    }
    let meta = std::fs::metadata(&canonical).map_err(|e| e.to_string())?;
    let mut ledger = ledger_before(args, &path)?;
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
    let warn = mark_after_warn(&mut ledger);
    Ok(ToolOutcome::ok(format!("已删除 {display}{warn}")).with_event(file_changes(json!([{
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
    let mut ledger = ledger_before(args, &path)?;
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("新建目录 {} 失败：{e}", path.display()))?;
    let warn = mark_after_warn(&mut ledger);
    Ok(ToolOutcome::ok(format!("已新建目录 {}{warn}", path.display())).with_event(
        file_changes(json!([{"path": path.display().to_string(), "action": "created"}])),
    ))
}

fn copy_recursive(from: &Path, to: &Path) -> Result<u64, String> {
    fn inner(from: &Path, to: &Path, visited: &mut std::collections::HashSet<PathBuf>,
        depth: usize) -> Result<u64, String> {
        if depth > 32 { return Err("复制深度超过 32，已停止（疑似链接环）".into()); }
        let meta = std::fs::symlink_metadata(from).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            // 默认不跟随符号链接（7）：敏感目标拒绝，其余复制为链接
            if path_is_sensitive(&from.display().to_string()) {
                return Err(format!("拒绝复制指向敏感位置的符号链接：{}", from.display()));
            }
            let target = std::fs::read_link(from).map_err(|e| e.to_string())?;
            #[cfg(unix)] std::os::unix::fs::symlink(&target, to).map_err(|e| e.to_string())?;
            #[cfg(windows)] std::os::windows::fs::symlink_file(&target, to).map_err(|e| e.to_string())?;
            return Ok(0);
        }
        if meta.is_dir() {
            let canon = std::fs::canonicalize(from).unwrap_or_else(|_| from.to_path_buf());
            if !visited.insert(canon) { return Ok(0); } // 防环
            std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
            let mut total = 0u64;
            for entry in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
                total += inner(&entry.path(), &to.join(entry.file_name()), visited, depth + 1)?;
            }
            Ok(total)
        } else {
            std::fs::copy(from, to).map_err(|e| e.to_string())
        }
    }
    inner(from, to, &mut std::collections::HashSet::new(), 0)
}

pub fn move_path(args: &Value) -> Result<ToolOutcome, String> {
    let from = require_path(args, "from")?;
    let to = require_path(args, "to")?;
    if to.exists() {
        return Err(format!("目标已存在：{}（不覆盖，先 delete 或换目标）", to.display()));
    }
    let mut ledger_from = ledger_before(args, &from)?;
    let mut ledger_to = ledger_before(args, &to)?;
    if std::fs::rename(&from, &to).is_err() {
        // 跨文件系统：复制后删源
        copy_recursive(&from, &to)?;
        if from.is_dir() {
            std::fs::remove_dir_all(&from).map_err(|e| e.to_string())?;
        } else {
            std::fs::remove_file(&from).map_err(|e| e.to_string())?;
        }
    }
    let warn = format!("{}{}", mark_after_warn(&mut ledger_from),
        mark_after_warn(&mut ledger_to));
    Ok(ToolOutcome::ok(format!(
        "已移动 {} → {}{warn}",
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
    let mut ledger_to = ledger_before(args, &to)?;
    let bytes = copy_recursive(&from, &to)?;
    let warn = mark_after_warn(&mut ledger_to);
    Ok(ToolOutcome::ok(format!(
        "已复制 {} → {}（{bytes} 字节）{warn}",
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
    let mut visited: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= SCAN_CAP {
            break;
        }
        // 已访 canonical 目录防链接环（7）；默认不跟随符号链接目录
        let canon = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !visited.insert(canon) { continue; }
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
            if file_type.is_symlink() {
                continue; // 不跟随链接（敏感判定已在上）
            } else if file_type.is_dir() {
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
            std::env::current_dir().unwrap_or_else(|_| expand_home("~"))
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
        std::env::current_dir().unwrap_or_else(|_| expand_home("~"))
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
