//! 系统 Git 白名单封装：只允许 status/diff/add/commit/log/branch/
//! checkout/push/pull/init，参数数组直传（不经 shell），`git -C <dir>` 执行。
//!
//! 无 git（PATH 里找不到）返回中文错误；git 本身的失败保留 stderr 原文，
//! 前缀标明是哪个操作失败。push/pull 不带任何用户参数，只走仓库已配置的
//! upstream；凭据交互被 `GIT_TERMINAL_PROMPT=0` 关掉，避免命令挂死等输入。

use std::path::{Component, Path};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::{DbError, Result};

/// `git status` 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    /// 当前分支；detached HEAD 时为 None。
    pub branch: Option<String>,
    /// upstream（如 `origin/main`），未配置时 None。
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFileStatus>,
    pub clean: bool,
}

/// status 中的一个文件。`status` 为 porcelain XY 码去空格
/// （如 `M` 已改、`A` 已暂存新增、`??` 未跟踪、`MM` 暂存后又改）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFileStatus {
    pub path: String,
    pub status: String,
}

/// `git log` 的一条记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitLogEntry {
    pub hash: String,
    pub short: String,
    /// 作者时间（ISO 8601）。
    pub date: String,
    pub message: String,
    pub author: String,
}

/// 本地分支。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
}

const ALLOWED: [&str; 10] = [
    "status", "diff", "add", "commit", "log", "branch", "checkout", "push", "pull", "init",
];

fn other(msg: impl Into<String>) -> DbError {
    DbError::Other(msg.into())
}

fn ensure_dir(dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() {
        return Err(other("Git 目录不能为空"));
    }
    if !dir.is_dir() {
        return Err(other(format!("目录不存在或不是文件夹：{}", dir.display())));
    }
    Ok(())
}

/// 执行白名单内的 git 子命令，返回 (stdout, stderr)。
fn run_git(dir: &Path, args: &[&str]) -> Result<(String, String)> {
    let sub = args.first().copied().unwrap_or("");
    if !ALLOWED.contains(&sub) {
        return Err(other(format!("不允许的 git 操作：{sub}")));
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        // 中文等非 ASCII 路径不转义，status 解析拿到的就是原名
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                other("未找到 git 命令，请先安装 Git 并确保它在 PATH 中")
            } else {
                other(format!("启动 git 失败：{e}"))
            }
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok((stdout, stderr))
    } else {
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            stdout.trim()
        } else {
            detail
        };
        Err(other(format!("git {sub} 失败：{detail}")))
    }
}

fn run_git_stdout(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(run_git(dir, args)?.0)
}

/// 写操作返回 stdout+stderr 合并文本（commit/push 的进度多在 stderr）。
fn run_git_combined(dir: &Path, args: &[&str]) -> Result<String> {
    let (stdout, stderr) = run_git(dir, args)?;
    let mut parts: Vec<&str> = Vec::new();
    if !stdout.trim().is_empty() {
        parts.push(stdout.trim());
    }
    if !stderr.trim().is_empty() {
        parts.push(stderr.trim());
    }
    Ok(parts.join("\n"))
}

/// 校验仓库内相对路径：拒绝绝对路径、`..` 与以 `-` 开头（防参数注入）。
fn check_rel_path(path: &str) -> Result<()> {
    let p = Path::new(path);
    if path.trim().is_empty()
        || path.starts_with('-')
        || p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err(other(format!("路径不合法（须为仓库内相对路径）：{path}")));
    }
    Ok(())
}

/// 校验分支名：拒绝选项注入与 git ref 非法字符。
fn check_branch(branch: &str) -> Result<()> {
    let b = branch.trim();
    if b.is_empty()
        || b.starts_with('-')
        || b.starts_with('.')
        || b.ends_with('.')
        || b.ends_with(".lock")
        || b.contains("..")
        || b.contains("//")
        || b.chars().any(|c| {
            c.is_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
    {
        return Err(other(format!("分支名不合法：{branch}")));
    }
    Ok(())
}

/// 解析 `git status --porcelain=v1 --branch` 输出。
pub fn parse_status_porcelain(text: &str) -> GitStatus {
    let mut status = GitStatus::default();
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            parse_branch_line(head.trim(), &mut status);
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let code = line[..2].trim().to_string();
        let mut path = line[3..].trim().to_string();
        // 重命名行：`R  old -> new`，取新路径
        if let Some((_, new)) = path.split_once(" -> ") {
            path = new.trim().to_string();
        }
        if path.len() >= 2 && path.starts_with('"') && path.ends_with('"') {
            path = path[1..path.len() - 1].replace("\\\"", "\"");
        }
        if !path.is_empty() {
            status.files.push(GitFileStatus { path, status: code });
        }
    }
    status.clean = status.files.is_empty();
    status
}

fn parse_branch_line(head: &str, status: &mut GitStatus) {
    // 形态：main...origin/main [ahead 1, behind 2] / main / HEAD (no branch)
    //      / No commits yet on main
    if let Some(rest) = head.strip_prefix("No commits yet on ") {
        status.branch = Some(rest.trim().to_string());
        return;
    }
    if head.starts_with("HEAD") {
        status.branch = None;
        return;
    }
    let (names, tracking) = match head.split_once('[') {
        Some((n, t)) => (n.trim(), Some(t.trim_end_matches(']'))),
        None => (head, None),
    };
    match names.split_once("...") {
        Some((branch, upstream)) => {
            status.branch = Some(branch.trim().to_string());
            status.upstream = Some(upstream.trim().to_string());
        }
        None => status.branch = Some(names.trim().to_string()),
    }
    if let Some(tracking) = tracking {
        for part in tracking.split(',') {
            let part = part.trim();
            if let Some(n) = part.strip_prefix("ahead ") {
                status.ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                status.behind = n.trim().parse().unwrap_or(0);
            }
        }
    }
}

/// 工作区状态（分支 + 文件列表，未跟踪文件展开到文件级）。
pub fn git_status(dir: &Path) -> Result<GitStatus> {
    ensure_dir(dir)?;
    let text = run_git_stdout(
        dir,
        &["status", "--porcelain=v1", "--branch", "--untracked-files=all"],
    )?;
    Ok(parse_status_porcelain(&text))
}

/// 差异文本：相对 HEAD（含已暂存与未暂存）；空仓库无 HEAD 时退回
/// 工作区 diff。`path` 为仓库内相对路径，None 看全部。
/// 未跟踪文件不在 diff 里（git 行为），先 add 后再看。
pub fn git_diff(dir: &Path, path: Option<&str>) -> Result<String> {
    ensure_dir(dir)?;
    let mut with_head: Vec<&str> = vec!["diff", "HEAD"];
    let mut plain: Vec<&str> = vec!["diff"];
    if let Some(p) = path.map(str::trim).filter(|p| !p.is_empty()) {
        check_rel_path(p)?;
        with_head.extend(["--", p]);
        plain.extend(["--", p]);
    }
    match run_git_stdout(dir, &with_head) {
        Ok(text) => Ok(text),
        Err(_) => run_git_stdout(dir, &plain),
    }
}

/// 暂存指定文件（仓库内相对路径）。
pub fn git_add(dir: &Path, paths: &[String]) -> Result<String> {
    ensure_dir(dir)?;
    if paths.is_empty() {
        return Err(other("没有要暂存的文件"));
    }
    for p in paths {
        check_rel_path(p)?;
    }
    let mut args: Vec<&str> = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git_combined(dir, &args)
}

/// 提交：`paths` 非空时先暂存这些文件再提交；为空则提交已暂存内容。
pub fn git_commit(dir: &Path, message: &str, paths: &[String]) -> Result<String> {
    ensure_dir(dir)?;
    if message.trim().is_empty() {
        return Err(other("提交信息不能为空"));
    }
    if !paths.is_empty() {
        git_add(dir, paths)?;
    }
    run_git_combined(dir, &["commit", "-m", message.trim()])
}

/// 最近 50 条提交记录（新到旧）。空仓库（尚无提交）返回空列表。
pub fn git_log(dir: &Path) -> Result<Vec<GitLogEntry>> {
    ensure_dir(dir)?;
    // 字段间 \x1f、记录间 \x1e 分隔，提交信息含空格/换行也不串位
    let format = "--pretty=format:%H%x1f%h%x1f%aI%x1f%s%x1f%an%x1e";
    let text = match run_git_stdout(dir, &["log", "-n", "50", format]) {
        Ok(t) => t,
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("does not have any commits")
                || msg.contains("bad default revision")
                || msg.contains("unknown revision")
                || msg.contains("ambiguous argument 'HEAD'")
            {
                return Ok(Vec::new());
            }
            return Err(e);
        }
    };
    Ok(parse_log(&text))
}

/// 解析 [`git_log`] 的分隔格式输出。
pub fn parse_log(text: &str) -> Vec<GitLogEntry> {
    text.split('\u{1e}')
        .map(str::trim)
        .filter(|rec| !rec.is_empty())
        .filter_map(|rec| {
            let fields: Vec<&str> = rec.split('\u{1f}').collect();
            if fields.len() < 5 {
                return None;
            }
            Some(GitLogEntry {
                hash: fields[0].trim().to_string(),
                short: fields[1].trim().to_string(),
                date: fields[2].trim().to_string(),
                message: fields[3].trim().to_string(),
                author: fields[4].trim().to_string(),
            })
        })
        .collect()
}

/// 本地分支列表（当前分支 `current=true`）。
pub fn git_branches(dir: &Path) -> Result<Vec<GitBranch>> {
    ensure_dir(dir)?;
    let text = run_git_stdout(dir, &["branch", "--format=%(refname:short)%09%(HEAD)"])?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let (name, head) = line.split_once('\t').unwrap_or((line, ""));
            let name = name.trim();
            if name.is_empty() {
                None
            } else {
                Some(GitBranch {
                    name: name.to_string(),
                    current: head.trim() == "*",
                })
            }
        })
        .collect())
}

/// 切换到已存在的本地分支。
pub fn git_checkout(dir: &Path, branch: &str) -> Result<String> {
    ensure_dir(dir)?;
    check_branch(branch)?;
    run_git_combined(dir, &["checkout", branch.trim()])
}

/// 推送到已配置的 upstream（无 upstream 时 git 报错原样返回）。
pub fn git_push(dir: &Path) -> Result<String> {
    ensure_dir(dir)?;
    run_git_combined(dir, &["push"])
}

/// 拉取已配置的 upstream。
pub fn git_pull(dir: &Path) -> Result<String> {
    ensure_dir(dir)?;
    run_git_combined(dir, &["pull"])
}

/// 初始化仓库：目录不存在时先创建，已是仓库时 git 幂等重初始化。
pub fn git_init(dir: &Path) -> Result<String> {
    if dir.as_os_str().is_empty() {
        return Err(other("Git 目录不能为空"));
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| other(format!("创建目录「{}」失败：{e}", dir.display())))?;
    run_git_combined(dir, &["init"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lmdb-git-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn parse_status_porcelain_cases() {
        let text = "## main...origin/main [ahead 2, behind 1]\n\
                    M  tables/users.sql\n\
                     M views/v1.sql\n\
                    ?? tables/new.sql\n\
                    R  tables/old.sql -> tables/renamed.sql\n";
        let st = parse_status_porcelain(text);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!(st.ahead, 2);
        assert_eq!(st.behind, 1);
        assert!(!st.clean);
        assert_eq!(st.files.len(), 4);
        assert_eq!(st.files[0].status, "M");
        assert_eq!(st.files[2].status, "??");
        assert_eq!(st.files[3].path, "tables/renamed.sql");

        let empty = parse_status_porcelain("## No commits yet on main\n");
        assert_eq!(empty.branch.as_deref(), Some("main"));
        assert!(empty.clean);

        let detached = parse_status_porcelain("## HEAD (no branch)\n");
        assert_eq!(detached.branch, None);
    }

    #[test]
    fn parse_log_records() {
        let text = "abc123\u{1f}abc\u{1f}2026-12-25T10:00:00+08:00\u{1f}feat: 加表\u{1f}张三\u{1e}\n\
                    def456\u{1f}def\u{1f}2026-12-24T09:00:00+08:00\u{1f}init\u{1f}李四\u{1e}";
        let log = parse_log(text);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].short, "abc");
        assert_eq!(log[0].message, "feat: 加表");
        assert_eq!(log[1].author, "李四");
    }

    #[test]
    fn rejects_injection_shaped_args() {
        assert!(check_rel_path("../outside.sql").is_err());
        assert!(check_rel_path("/etc/passwd").is_err());
        assert!(check_rel_path("--force").is_err());
        assert!(check_rel_path("tables/users.sql").is_ok());
        assert!(check_branch("-b").is_err());
        assert!(check_branch("feat..x").is_err());
        assert!(check_branch("feature/model-v2").is_ok());
    }

    #[test]
    fn git_round_trip_in_temp_repo() {
        if !git_available() {
            return; // 无 git 环境只验解析逻辑（上面两个用例）
        }
        let dir = temp_dir("roundtrip");
        git_init(&dir).unwrap();
        // 提交身份只写本仓库配置，不动全局
        for (k, v) in [("user.email", "test@lmdesk.local"), ("user.name", "LmDesk Test")] {
            Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["config", k, v])
                .output()
                .unwrap();
        }
        assert!(git_log(&dir).unwrap().is_empty(), "空仓库 log 应为空");
        std::fs::create_dir_all(dir.join("tables")).unwrap();
        std::fs::write(dir.join("tables/users.sql"), "CREATE TABLE users (id INT);\n").unwrap();
        let st = git_status(&dir).unwrap();
        assert_eq!(st.files.len(), 1);
        assert_eq!(st.files[0].path, "tables/users.sql");
        assert_eq!(st.files[0].status, "??");

        git_commit(&dir, "feat: users 表", &["tables/users.sql".to_string()]).unwrap();
        let st = git_status(&dir).unwrap();
        assert!(st.clean);
        let branch = st.branch.clone().expect("应有当前分支");
        let log = git_log(&dir).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].message, "feat: users 表");
        assert_eq!(log[0].author, "LmDesk Test");
        assert!(!log[0].hash.is_empty() && !log[0].short.is_empty());

        // 改文件后 diff 能看到，分支列表/切换可用
        std::fs::write(dir.join("tables/users.sql"), "CREATE TABLE users (id BIGINT);\n").unwrap();
        let diff = git_diff(&dir, Some("tables/users.sql")).unwrap();
        assert!(diff.contains("BIGINT"), "diff 应含新内容：{diff}");
        Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["branch", "feature-x"])
            .output()
            .unwrap();
        let branches = git_branches(&dir).unwrap();
        assert!(branches.iter().any(|b| b.name == branch && b.current));
        assert!(branches.iter().any(|b| b.name == "feature-x" && !b.current));
        // 工作区有未提交改动且目标分支同文件版本一致时可切换；先还原再切
        std::fs::write(dir.join("tables/users.sql"), "CREATE TABLE users (id INT);\n").unwrap();
        git_checkout(&dir, "feature-x").unwrap();
        assert_eq!(git_status(&dir).unwrap().branch.as_deref(), Some("feature-x"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
